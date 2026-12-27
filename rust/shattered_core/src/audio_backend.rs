//! The audio device as the game sees it: `cellAudio`'s ports, and the way from
//! their rings to whatever plays them.
//!
//! The game writes blocks of 256 samples into a port's ring in guest memory, ahead
//! of a read index that moves 187.5 times a second. Two threads of the host do the
//! rest:
//!
//! - One calls [`AudioOutput::pump`] and sleeps as long as that says. Each call
//!   takes at most one block out of every running port, mixes them to stereo and
//!   puts the result into a queue. Only this moves a read index.
//! - The device's callback takes samples from the queue with
//!   [`AudioOutput::read`]. It never waits, never sees guest memory, and gets
//!   silence when the queue is empty.
//!
//! The game waits for the index in a loop that nothing else ends, so the index has
//! to go on whatever the device does: no device, one that went away, or one that
//! stopped asking. All of that is the same silent clock.
//!
//! There is no code for a real device here, no clock and no thread, so everything
//! can be tested with made-up ones. The C ABI is `shattered_audio_*` in
//! [`crate::ffi`]. The rules: `docs/wave3_audio.md`, "Contract of the Rust backend".

use crate::guest::GuestMemory;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

/// Samples of each channel in a block, at 48 kHz.
pub const BLOCK: usize = 256;
/// The singles of a finished block: left and right in turn.
pub type Stereo = [f32; 2 * BLOCK];
/// How many ports there are.
pub const PORTS: usize = 8;
/// Where the first port's ring is in guest memory. The host has to make
/// [`PORT_SIZE`] bytes for each port usable there.
pub const RINGS: u32 = 0x5800_0000;
/// From one port's ring to the next one's.
pub const PORT_SIZE: u32 = 0x20_0000;
/// From a ring to its read index.
const INDEX: u32 = 0x10_0000;

/// What the library's functions return when something is wrong. The game does not
/// look at any of them, so nothing here fails for want of a device.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(u32)]
pub enum Error {
    /// `cellAudioInit` a second time.
    AlreadyInitialized = 0x8031_0701,
    /// Anything before `cellAudioInit`.
    NotInitialized = 0x8031_0703,
    /// A null pointer, or a number of channels or blocks that there is not.
    Parameter = 0x8031_0704,
    /// All ports are open.
    NoFreePort = 0x8031_0705,
    /// `cellAudioPortStart` a second time.
    AlreadyRunning = 0x8031_0706,
    /// No such port, or it is not open.
    NotOpen = 0x8031_0707,
    /// `cellAudioPortStop` without a start.
    NotRunning = 0x8031_0708,
}

// ==== when to mix =============================================================

/// 256 samples at 48 kHz are 16,000,000 / 3 nanoseconds.
const THREE_PERIODS_NS: u64 = 16_000_000;
/// With this many blocks queued a period is left out: the device's clock is slower
/// than the host's.
const QUEUE_HIGH: u32 = 6;
/// With fewer than this many the next block comes at once: it is faster, or it has
/// just started.
const QUEUE_LOW: u32 = 2;
/// More periods late than this, and what was missed is dropped.
const LATE_PERIODS: u64 = 4;
/// So many periods left out in a row, and nothing taken from the queue meanwhile:
/// the device has stopped without telling. The index must not wait for it.
const STUCK_PERIODS: u32 = 3;

/// What to do now.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Decision {
    Mix,
    Skip,
    SleepUntil(u64),
}

/// The clock of the read indices. Period n is due at `start + n` periods, computed
/// from n, so that nothing adds up.
#[derive(Clone, Copy, Debug)]
struct Pace {
    start: u64,
    period: u64,
}
impl Pace {
    /// Whether a block is due at `now`. `queued` is how many the device has left, if
    /// there is a device. One call never stands for more than one block.
    fn decide(&mut self, now: u64, queued: Option<u32>) -> Decision {
        let mut due = self.start + self.period * THREE_PERIODS_NS / 3;
        if now.saturating_sub(due) > LATE_PERIODS * THREE_PERIODS_NS / 3 {
            *self = Self { start: now, period: 0 };
            due = now;
        }
        if now < due {
            if queued.is_some_and(|blocks| blocks < QUEUE_LOW) {
                *self = Self { start: now, period: 1 };
                return Decision::Mix;
            }
            return Decision::SleepUntil(due);
        }
        self.period += 1;
        if queued.is_some_and(|blocks| blocks >= QUEUE_HIGH) { Decision::Skip } else { Decision::Mix }
    }
}

// ==== the queue ===============================================================

/// In frames, a sample for each side.
const QUEUE_FRAMES: u32 = 8 * BLOCK as u32;

/// Finished blocks on their way to the device: one thread puts them in, one takes
/// them out, and neither waits. Positions count frames since the start, and wrap.
struct Queue {
    samples: [[AtomicU32; 2]; QUEUE_FRAMES as usize],
    written: AtomicU32,
    taken: AtomicU32,
    /// Everything before this is too old to be played. The reader skips it.
    skip_to: AtomicU32,
    /// How often the device asked, whether or not there was anything.
    asked: AtomicU32,
}
impl Queue {
    const fn new() -> Self {
        Self {
            samples: [const { [const { AtomicU32::new(0) }; 2] }; QUEUE_FRAMES as usize],
            written: AtomicU32::new(0),
            taken: AtomicU32::new(0),
            skip_to: AtomicU32::new(0),
            asked: AtomicU32::new(0),
        }
    }
    fn frame(&self, position: u32) -> &[AtomicU32; 2] {
        &self.samples[(position % QUEUE_FRAMES) as usize]
    }
    /// The first frame that is still to be played.
    fn next(&self) -> u32 {
        let (taken, skip_to) = (self.taken.load(Ordering::Acquire), self.skip_to.load(Ordering::Acquire));
        if (skip_to.wrapping_sub(taken) as i32) > 0 { skip_to } else { taken }
    }
    fn frames(&self) -> u32 {
        self.written.load(Ordering::Acquire).wrapping_sub(self.next())
    }

    // The writer's.
    fn put(&self, block: &Stereo) {
        let at = self.written.load(Ordering::Relaxed);
        // Of what is skipped, the reader can be reading some right now.
        if at.wrapping_sub(self.taken.load(Ordering::Acquire)) > QUEUE_FRAMES - BLOCK as u32 {
            return;
        }
        for (i, frame) in block.chunks_exact(2).enumerate() {
            for (to, sample) in self.frame(at.wrapping_add(i as u32)).iter().zip(frame) {
                to.store(sample.to_bits(), Ordering::Relaxed);
            }
        }
        self.written.store(at.wrapping_add(BLOCK as u32), Ordering::Release);
    }
    fn drop_all(&self) {
        self.skip_to.store(self.written.load(Ordering::Relaxed), Ordering::Release);
    }

    // The reader's.
    fn take(&self, out: &mut [f32]) -> usize {
        self.asked.fetch_add(1, Ordering::Relaxed);
        let start = self.next();
        let ready = self.written.load(Ordering::Acquire).wrapping_sub(start) as usize;
        let count = ready.min(out.len() / 2);
        let (played, silent) = out.split_at_mut(2 * count);
        for (i, frame) in played.chunks_exact_mut(2).enumerate() {
            for (to, sample) in frame.iter_mut().zip(self.frame(start.wrapping_add(i as u32))) {
                *to = f32::from_bits(sample.load(Ordering::Relaxed));
            }
        }
        silent.fill(0.0);
        self.taken.store(start.wrapping_add(count as u32), Ordering::Release);
        count
    }
}

// ==== ports ===================================================================

/// An open port.
#[derive(Clone, Copy, Debug)]
struct Port {
    ring: u32,
    channels: u32,
    blocks: u32,
    level: f32,
    running: bool,
    /// The block that is played next.
    index: u32,
}
impl Port {
    fn block_size(&self) -> u32 {
        self.channels * BLOCK as u32 * 4
    }

    /// Plays the next block: adds it to `mix`, clears it, and only then moves the
    /// index. A block that the game does not fill in time is silence, not the sound
    /// of a turn ago, and the game cannot see an index before a cleared block.
    fn step(&mut self, memory: &impl GuestMemory, mix: &mut Stereo) {
        let block = self.ring + self.index * self.block_size();
        for (i, sides) in mix.chunks_exact_mut(2).enumerate() {
            let sample = |channel: u32| {
                let at = block + (i as u32 * self.channels + channel) * 4;
                f32::from_bits(memory.read_u32(at)) * self.level
            };
            let mut played = [sample(0), sample(1)];
            if self.channels == 8 {
                // Both sides get the center and the subwoofer.
                let (center, subwoofer) = (sample(2) * 0.707, sample(3) * 0.5);
                for (side, played) in (0..).zip(&mut played) {
                    *played += center + subwoofer + sample(4 + side) * 0.5 + sample(6 + side) * 0.3;
                }
            }
            for (side, played) in sides.iter_mut().zip(played) {
                *side += played;
            }
        }
        for at in (block..block + self.block_size()).step_by(8) {
            memory.write_u64(at, 0);
        }
        self.index = (self.index + 1) % self.blocks;
        memory.write_u64(self.ring + INDEX, self.index.into());
    }
}

/// What the library's functions and [`AudioOutput::pump`] share.
struct State {
    initialized: bool,
    ports: [Option<Port>; PORTS],
    pace: Option<Pace>,
    /// [`Queue::asked`] when it last went up, and the periods left out since.
    asked: u32,
    left_out: u32,
    /// The device has stopped without telling.
    stuck: bool,
}
impl State {
    const CLOSED: Self = Self { initialized: false, ports: [None; PORTS], pace: None, asked: 0, left_out: 0, stuck: false };

    fn ready(&mut self) -> Result<&mut Self, Error> {
        if self.initialized { Ok(self) } else { Err(Error::NotInitialized) }
    }
    fn open_port(&mut self, number: u32) -> Result<&mut Port, Error> {
        self.ready()?.ports.get_mut(number as usize).and_then(Option::as_mut).ok_or(Error::NotOpen)
    }
}

/// What [`AudioOutput::pump`] did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pumped {
    /// Took a block from every running port. Call again at once.
    Mixed,
    /// Left a period out, as the device has enough. Call again at once.
    LeftOut,
    /// Nothing: there is nothing to do until then.
    SleepUntil(u64),
}

/// The library, its ports and the way to the device. Can be used from any thread.
pub struct AudioOutput {
    rings: u32,
    /// Held while blocks are taken out of the rings: who stops a port has it after
    /// that, so nothing touches the ring any more.
    state: Mutex<State>,
    queue: Queue,
    has_device: AtomicBool,
    /// For the log: blocks taken out of the rings, and the bits of the loudest
    /// sample since somebody asked. Without a sign, floats order like their bits.
    blocks: AtomicU64,
    peak: AtomicU32,
}

impl Default for AudioOutput {
    fn default() -> Self {
        Self::new(RINGS)
    }
}

impl AudioOutput {
    /// One that is not initialized, with no device, and with its rings from this
    /// guest address on.
    pub const fn new(rings: u32) -> Self {
        Self {
            rings,
            state: Mutex::new(State::CLOSED),
            queue: Queue::new(),
            has_device: AtomicBool::new(false),
            blocks: AtomicU64::new(0),
            peak: AtomicU32::new(0),
        }
    }
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|broken| broken.into_inner())
    }

    // ---- the library ----

    /// `cellAudioInit`. Works without a device.
    pub fn init(&self) -> Result<(), Error> {
        let mut state = self.state();
        if state.initialized {
            return Err(Error::AlreadyInitialized);
        }
        *state = State { initialized: true, ..State::CLOSED };
        Ok(())
    }
    /// `cellAudioQuit`: closes all ports. What is still queued is not played.
    pub fn quit(&self) -> Result<(), Error> {
        let mut state = self.state();
        *state.ready()? = State::CLOSED;
        self.queue.drop_all();
        Ok(())
    }
    /// `cellAudioPortOpen`: `parameters` has channels, blocks and attributes, 64 bits
    /// each, then the level. Writes the port's number to `number`.
    pub fn port_open(&self, memory: &impl GuestMemory, parameters: u32, number: u32) -> Result<(), Error> {
        let mut state = self.state();
        state.ready()?;
        if parameters == 0 || number == 0 {
            return Err(Error::Parameter);
        }
        let (channels, blocks) = (memory.read_u64(parameters), memory.read_u64(parameters + 8));
        if !matches!(channels, 2 | 8) || !matches!(blocks, 8 | 16 | 32) {
            return Err(Error::Parameter);
        }
        let level = f32::from_bits(memory.read_u32(parameters + 24));
        let free = state.ports.iter().position(Option::is_none).ok_or(Error::NoFreePort)?;
        let port = Port {
            ring: self.rings + free as u32 * PORT_SIZE,
            channels: channels as u32,
            blocks: blocks as u32,
            // The game asks for 0, and wants to be heard.
            level: if level > 0.0 && level <= 1.0 { level } else { 1.0 },
            running: false,
            index: 0,
        };
        for at in (port.ring..port.ring + port.blocks * port.block_size()).step_by(8) {
            memory.write_u64(at, 0);
        }
        memory.write_u64(port.ring + INDEX, 0);
        memory.write_u32(number, free as u32);
        state.ports[free] = Some(port);
        Ok(())
    }
    /// `cellAudioGetPortConfig`: writes 0x20 bytes to `config`. For a port that is
    /// not open they are 0, which says so.
    pub fn port_config(&self, memory: &impl GuestMemory, number: u32, config: u32) -> Result<(), Error> {
        let mut state = self.state();
        let port = match state.open_port(number) {
            Err(Error::NotInitialized) => return Err(Error::NotInitialized),
            port => port.map(|port| *port),
        };
        if config == 0 {
            return Err(Error::Parameter);
        }
        let Ok(port) = port else {
            (0..0x20).step_by(8).for_each(|offset| memory.write_u64(config + offset, 0));
            return Err(Error::NotOpen);
        };
        memory.write_u32(config, port.ring + INDEX);
        memory.write_u32(config + 0x4, if port.running { 2 } else { 1 });
        memory.write_u64(config + 0x8, port.channels.into());
        memory.write_u64(config + 0x10, port.blocks.into());
        memory.write_u32(config + 0x18, port.blocks * port.block_size());
        memory.write_u32(config + 0x1C, port.ring);
        Ok(())
    }
    /// `cellAudioPortStart`.
    pub fn port_start(&self, number: u32) -> Result<(), Error> {
        match self.state().open_port(number)? {
            Port { running: true, .. } => Err(Error::AlreadyRunning),
            port => {
                port.running = true;
                Ok(())
            }
        }
    }
    /// `cellAudioPortStop`. When it returns, nothing reads or clears the ring.
    pub fn port_stop(&self, number: u32) -> Result<(), Error> {
        match self.state().open_port(number)? {
            Port { running: false, .. } => Err(Error::NotRunning),
            port => {
                port.running = false;
                Ok(())
            }
        }
    }
    /// `cellAudioPortClose`. Stops it too.
    pub fn port_close(&self, number: u32) -> Result<(), Error> {
        let mut state = self.state();
        state.open_port(number)?;
        state.ports[number as usize] = None;
        Ok(())
    }

    // ---- the host ----

    /// Does what is due at `now`, in nanoseconds of a clock that never goes back.
    /// One thread of the host calls this in a loop, from `init` to `quit` or longer.
    pub fn pump(&self, memory: &impl GuestMemory, now: u64) -> Pumped {
        let mut state = self.state();
        if !state.initialized {
            return Pumped::SleepUntil(now + THREE_PERIODS_NS / 3);
        }
        let asked = self.queue.asked.load(Ordering::Relaxed);
        if asked != state.asked {
            (state.asked, state.left_out, state.stuck) = (asked, 0, false);
        }
        let plays = self.has_device.load(Ordering::Acquire) && !state.stuck;
        let queued = plays.then(|| self.queue.frames() / BLOCK as u32);
        match state.pace.get_or_insert(Pace { start: now, period: 0 }).decide(now, queued) {
            Decision::SleepUntil(due) => return Pumped::SleepUntil(due),
            Decision::Skip => {
                state.left_out += 1;
                if state.left_out >= STUCK_PERIODS {
                    state.stuck = true;
                    self.queue.drop_all();
                }
                return Pumped::LeftOut;
            }
            Decision::Mix => state.left_out = 0,
        }
        let mut mix = [0.0; 2 * BLOCK];
        let mut played = false;
        for port in state.ports.iter_mut().flatten().filter(|port| port.running) {
            port.step(memory, &mut mix);
            played = true;
        }
        if played {
            let peak = mix.iter().fold(0.0, |peak: f32, x| peak.max(x.abs())); // a NaN does not count
            self.peak.fetch_max(peak.to_bits(), Ordering::Relaxed);
            self.blocks.fetch_add(1, Ordering::Relaxed);
        }
        if plays {
            mix.iter_mut().for_each(|x| *x = x.clamp(-1.0, 1.0)); // a NaN stays one
            self.queue.put(&mix);
        }
        Pumped::Mixed
    }

    /// Fills `out` with what is to be played next, left and right in turn, and with
    /// silence where there is nothing. Returns how many frames were not silence for
    /// that reason. For the device's callback: no locks, no memory, no system calls.
    pub fn read(&self, out: &mut [f32]) -> usize {
        self.queue.take(out)
    }
    /// Says whether there is a device that calls [`Self::read`]. Whatever is queued
    /// is dropped: it would be late on the next one.
    pub fn set_device(&self, present: bool) {
        self.has_device.store(present, Ordering::Release);
        self.queue.drop_all();
    }
    /// How many blocks came out of the rings so far, with a device or without: how
    /// often a running port's read index moved.
    pub fn blocks(&self) -> u64 {
        self.blocks.load(Ordering::Relaxed)
    }
    /// The loudest sample since the last call, before the limits.
    pub fn take_peak(&self) -> f32 {
        f32::from_bits(self.peak.swap(0, Ordering::Relaxed))
    }
    /// How many frames wait to be played.
    pub fn queued(&self) -> u32 {
        self.queue.frames()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::audio_mgr;
    use crate::guest::{GuestCalls, PpuContext, System};
    use std::cell::{Cell, RefCell};
    use std::time::{Duration, Instant};

    /// Memory that threads can share: aligned accesses only.
    pub(crate) struct SharedRam(Vec<AtomicU32>);
    impl SharedRam {
        pub(crate) fn new(bytes: usize) -> Self {
            Self((0..bytes / 4).map(|_| AtomicU32::new(0)).collect())
        }
        fn word(&self, address: u32) -> &AtomicU32 {
            assert_eq!(address % 4, 0, "{address:#x}");
            &self.0[address as usize / 4]
        }
    }
    impl GuestMemory for SharedRam {
        fn read_u8(&self, a: u32) -> u8 { self.read_u32(a & !3).to_be_bytes()[a as usize % 4] }
        fn read_u16(&self, _: u32) -> u16 { unreachable!() }
        fn read_u32(&self, a: u32) -> u32 { self.word(a).load(Ordering::Acquire) }
        fn read_u64(&self, a: u32) -> u64 { u64::from(self.read_u32(a)) << 32 | u64::from(self.read_u32(a + 4)) }
        fn write_u8(&self, a: u32, v: u8) {
            // Other threads write the other bytes of the word.
            let word = self.word(a & !3);
            let mut old = word.load(Ordering::Acquire);
            loop {
                let mut bytes = old.to_be_bytes();
                bytes[a as usize % 4] = v;
                match word.compare_exchange_weak(old, u32::from_be_bytes(bytes), Ordering::AcqRel, Ordering::Acquire) {
                    Ok(_) => return,
                    Err(now) => old = now,
                }
            }
        }
        fn write_u16(&self, _: u32, _: u16) { unreachable!() }
        fn write_u32(&self, a: u32, v: u32) { self.word(a).store(v, Ordering::Release) }
        fn write_u64(&self, a: u32, v: u64) {
            self.write_u32(a, (v >> 32) as u32);
            self.write_u32(a + 4, v as u32);
        }
    }

    /// Behind all of the mixer's variables.
    const RING: u32 = 0x90_0000;
    const PARAMETERS: u32 = 0x100;
    const NUMBER: u32 = 0x140;
    const CONFIG: u32 = 0x160;
    const STACK: u32 = 0x8000;
    const MILLISECOND: u64 = 1_000_000;
    const SECOND: u64 = 1000 * MILLISECOND;

    /// The library with one running port of 8 channels and 8 blocks, as the game has it.
    fn playing() -> (SharedRam, Box<AudioOutput>) {
        let (memory, output) = (SharedRam::new((RING + 2 * PORT_SIZE) as usize), Box::new(AudioOutput::new(RING)));
        output.init().unwrap();
        open(&output, &memory, [8, 8], 0.0).unwrap();
        output.port_start(0).unwrap();
        (memory, output)
    }
    fn open(output: &AudioOutput, memory: &SharedRam, [channels, blocks]: [u64; 2], level: f32) -> Result<(), Error> {
        memory.write_u64(PARAMETERS, channels);
        memory.write_u64(PARAMETERS + 8, blocks);
        memory.write_u32(PARAMETERS + 24, level.to_bits());
        output.port_open(memory, PARAMETERS, NUMBER)
    }
    fn index(memory: &SharedRam) -> u32 {
        memory.read_u64(RING + INDEX) as u32
    }

    /// A device that asks for so many frames every so often.
    struct Device { every: f64, frames: usize, next: f64 }
    impl Device {
        /// One whose clock is this much faster than the host's.
        fn new(frames: usize, faster: f64, start: u64) -> Self {
            Self { every: frames as f64 / 48_000.0 * SECOND as f64 / (1.0 + faster), frames, next: start as f64 }
        }
    }
    /// The host's side on a made-up clock.
    struct Host { now: u64, pump_at: u64, device: Option<Device>, steps: Vec<u64>, queued: Vec<u32>, heard: Vec<usize> }
    impl Host {
        fn new() -> Self {
            Self { now: 0, pump_at: 0, device: None, steps: vec![], queued: vec![], heard: vec![] }
        }
        /// Runs both threads up to this time. The host's sleeps are exact.
        fn run(&mut self, output: &AudioOutput, memory: &impl GuestMemory, until: u64) {
            loop {
                let asks = self.device.as_ref().map_or(u64::MAX, |d| d.next as u64);
                let next = self.pump_at.min(asks);
                if next > until {
                    break;
                }
                self.now = self.now.max(next);
                if asks <= self.pump_at {
                    let device = self.device.as_mut().unwrap();
                    self.heard.push(output.read(&mut vec![0.0; 2 * device.frames]));
                    device.next += device.every;
                } else {
                    match output.pump(memory, self.now) {
                        Pumped::Mixed => self.steps.push(self.now),
                        Pumped::LeftOut => {}
                        Pumped::SleepUntil(due) => {
                            assert!(due > self.now);
                            self.pump_at = due;
                        }
                    }
                }
                self.queued.push(output.queued());
            }
            self.now = until;
        }
        fn longest_pause(&self) -> u64 {
            self.steps.windows(2).map(|pair| pair[1] - pair[0]).max().unwrap()
        }
    }
    const PERIOD: u64 = THREE_PERIODS_NS / 3 + 1;

    // ---- B5 to B7 and B11: the clock ----

    #[test]
    fn b5_without_a_device_the_index_goes_on() {
        let (memory, output) = playing();
        let mut host = Host::new();
        host.run(&output, &memory, 10 * SECOND);
        assert!((1874..=1876).contains(&host.steps.len()), "{}", host.steps.len());
        assert_eq!(index(&memory), host.steps.len() as u32 % 8);
        assert!(host.longest_pause() <= PERIOD);
        assert_eq!(output.queued(), 0);
        assert_eq!(output.blocks(), host.steps.len() as u64);
    }

    #[test]
    fn only_blocks_of_a_running_port_are_counted() {
        let (memory, output) = playing();
        let mut host = Host::new();
        memory.write_u32(RING, (-0.5_f32).to_bits());
        memory.write_u32(RING + 32, f32::NAN.to_bits());
        host.run(&output, &memory, SECOND);
        assert_eq!((output.take_peak(), output.take_peak()), (0.5, 0.0));
        output.port_stop(0).unwrap();
        let stopped = output.blocks();
        host.run(&output, &memory, 2 * SECOND);
        assert_eq!(output.blocks(), stopped);
        assert_eq!(index(&memory), stopped as u32 % 8);
    }

    #[test]
    fn b6_a_device_that_goes_does_not_stop_the_index() {
        for says_so in [true, false] {
            for frames in [256, 512, 1024] {
                let (memory, output) = playing();
                let mut host = Host::new();
                output.set_device(true);
                host.device = Some(Device::new(frames, 0.0, 0));
                host.run(&output, &memory, SECOND);
                assert!(output.queued() > 0);
                if says_so {
                    output.set_device(false);
                }
                host.device = None;
                host.run(&output, &memory, 3 * SECOND);
                assert_eq!(output.queued(), 0, "nothing old is left to play");
                let back = host.heard.len();
                output.set_device(true);
                host.device = Some(Device::new(frames, 0.0, 3 * SECOND));
                host.run(&output, &memory, 4 * SECOND);

                assert!(host.longest_pause() <= 5 * PERIOD, "{says_so} {frames}: {}", host.longest_pause());
                assert!((745..=755).contains(&host.steps.len()), "{}", host.steps.len());
                let missing = host.heard[back + 2..].iter().filter(|&&heard| heard < frames).count();
                assert_eq!(missing, 0, "{says_so} {frames}: it plays again");
                output.port_stop(0).unwrap();
                let stopped = index(&memory);
                host.run(&output, &memory, 5 * SECOND);
                assert_eq!(index(&memory), stopped);
            }
        }
    }

    #[test]
    fn b7_what_a_frozen_host_missed_is_dropped() {
        for has_device in [false, true] {
            let (memory, output) = playing();
            let mut host = Host::new();
            output.set_device(has_device);
            host.device = has_device.then(|| Device::new(256, 0.0, 0));
            host.run(&output, &memory, SECOND);
            let before = host.steps.len();
            // The device plays on, and what is queued runs out.
            let mut rest = [0.0; 512];
            while has_device && output.read(&mut rest) > 0 {}
            (host.now, host.pump_at) = (2 * SECOND, 2 * SECOND);
            if let Some(device) = &mut host.device {
                device.next = 2.0 * SECOND as f64 + 1000.0;
            }
            // One call, one block at most.
            let was = index(&memory);
            assert_eq!(output.pump(&memory, host.now), Pumped::Mixed);
            assert_eq!(index(&memory), (was + 1) % 8);
            host.run(&output, &memory, 2 * SECOND + MILLISECOND / 1000);
            // A device that has nothing left gets two blocks at once. That is no burst.
            assert!(host.steps.len() - before <= if has_device { 2 } else { 0 }, "{}", host.steps.len() - before);
            host.run(&output, &memory, 3 * SECOND);
            let after = host.steps.len() - before;
            assert!((186..=191).contains(&after), "{has_device}: {after}");
        }
    }

    /// Up to 4 periods late, all of them are made up for and the clock stays as it
    /// was. After more it starts anew.
    #[test]
    fn b7_a_host_that_is_a_little_late_catches_up() {
        for (late, blocks, next) in [(0, 1, 1), (1, 2, 2), (4, 5, 5)] {
            let (memory, output) = playing();
            assert_eq!(output.pump(&memory, 0), Pumped::Mixed);
            let period = |n: u64| n * THREE_PERIODS_NS / 3;
            let now = period(1 + late);
            for _ in 0..blocks {
                assert_eq!(output.pump(&memory, now), Pumped::Mixed);
            }
            assert_eq!(output.pump(&memory, now), Pumped::SleepUntil(period(1 + next)), "{late}");
            assert_eq!(index(&memory), 1 + blocks);
            let (memory, output) = playing();
            assert_eq!(output.pump(&memory, 0), Pumped::Mixed);
            let now = period(5) + 2 + period(late);
            assert_eq!(output.pump(&memory, now), Pumped::Mixed);
            assert_eq!(output.pump(&memory, now), Pumped::SleepUntil(now + period(1)));
        }
    }

    #[test]
    fn b11_two_clocks_that_differ_stay_together() {
        // Ten minutes for each, side by side.
        std::thread::scope(|threads| {
            for (frames, faster) in [(256, -0.001), (256, 0.001), (512, -0.001), (512, 0.001)] {
                threads.spawn(move || ten_minutes(frames, faster));
            }
        });
    }
    fn ten_minutes(frames: usize, faster: f64) {
        let output = Box::new(AudioOutput::new(RING));
        let memory = SharedRam::new(8);
        output.init().unwrap();
        output.set_device(true);
        let mut host = Host::new();
        host.device = Some(Device::new(frames, faster, 0));
        host.run(&output, &memory, 600 * SECOND);
        let most = host.queued.iter().max().unwrap();
        assert!(*most <= 6 * BLOCK as u32, "{frames} {faster}: {most}");
        let silent = host.heard[1..].iter().filter(|&&heard| heard < frames).count();
        assert_eq!(silent, 0, "{frames} {faster}");
        assert!(host.longest_pause() <= 2 * PERIOD);
        // As many blocks as the device has played.
        let played = 600.0 * 187.5 * (1.0 + faster);
        assert!((host.steps.len() as f64 - played).abs() < 8.0, "{} {played}", host.steps.len());
    }

    // ---- B9 and B10: the sound ----

    /// Memory that looks whether the block is clear when the index moves.
    struct Watched<'a> { memory: &'a SharedRam, block: u32, bytes: u32, moves: Cell<u32> }
    impl GuestMemory for Watched<'_> {
        fn read_u8(&self, a: u32) -> u8 { self.memory.read_u8(a) }
        fn read_u16(&self, a: u32) -> u16 { self.memory.read_u16(a) }
        fn read_u32(&self, a: u32) -> u32 { self.memory.read_u32(a) }
        fn read_u64(&self, a: u32) -> u64 { self.memory.read_u64(a) }
        fn write_u8(&self, _: u32, _: u8) { unreachable!() }
        fn write_u16(&self, _: u32, _: u16) { unreachable!() }
        fn write_u32(&self, _: u32, _: u32) { unreachable!() }
        fn write_u64(&self, a: u32, v: u64) {
            if a == RING + INDEX {
                assert!((self.block..self.block + self.bytes).step_by(4).all(|a| self.memory.read_u32(a) == 0));
                self.moves.set(self.moves.get() + 1);
            } else {
                assert!((self.block..self.block + self.bytes).contains(&a), "{a:#x} is of another block");
            }
            self.memory.write_u64(a, v);
        }
    }
    /// What one block of these samples, the same all along it, sounds like.
    fn sound(channels: u64, level: f32, samples: &[f32]) -> [f32; 2] {
        let memory = SharedRam::new((RING + 2 * PORT_SIZE) as usize);
        let output = Box::new(AudioOutput::new(RING));
        output.init().unwrap();
        open(&output, &memory, [channels, 8], level).unwrap();
        output.port_start(0).unwrap();
        output.set_device(true);
        for i in 0..BLOCK as u32 * channels as u32 {
            memory.write_u32(RING + 4 * i, samples[i as usize % samples.len()].to_bits());
        }
        memory.write_u32(RING + 0x400 * channels as u32, 7); // the next block's
        let watched = Watched { memory: &memory, block: RING, bytes: 0x400 * channels as u32, moves: Cell::new(0) };
        assert_eq!(output.pump(&watched, 0), Pumped::Mixed);
        assert_eq!((watched.moves.get(), index(&memory)), (1, 1));
        assert_eq!(memory.read_u32(RING + 0x400 * channels as u32), 7);
        let mut out = [9.0; 2 * BLOCK + 2];
        assert_eq!(output.read(&mut out), BLOCK);
        assert_eq!(out[2 * BLOCK..], [0.0; 2], "silence where there is nothing");
        assert!(out[..2 * BLOCK].chunks(2).all(|frame| frame.iter().zip(&out).all(|(a, b)| a.to_bits() == b.to_bits())));
        [out[0], out[1]]
    }

    #[test]
    fn b9_every_channel_is_heard_where_it_belongs() {
        let expected = [[0.5, 0.0], [0.0, 0.5], [0.3535, 0.3535], [0.25, 0.25], [0.25, 0.0], [0.0, 0.25], [0.15, 0.0], [0.0, 0.15]];
        for (channel, sides) in expected.into_iter().enumerate() {
            let mut samples = [0.0; 8];
            samples[channel] = 0.5;
            let heard = sound(8, 0.0, &samples);
            assert!(heard.iter().zip(sides).all(|(a, b)| (a - b).abs() < 1e-7), "{channel}: {heard:?}");
        }
        assert_eq!(sound(2, 0.0, &[0.5, 0.25]), [0.5, 0.25]);
        // The order of the sums, bit for bit.
        let c = [0.011f32, -0.017, 0.123, 0.0457, -0.0911, 0.0333, 0.271, -0.182];
        let side = |front: f32, back: f32, side: f32| 0.0 + (front + (((c[2] * 0.707 + c[3] * 0.5) + back * 0.5) + side * 0.3));
        assert_eq!(sound(8, 0.0, &c), [side(c[0], c[4], c[6]), side(c[1], c[5], c[7])]);
    }

    #[test]
    fn b10_what_is_too_loud_is_cut() {
        assert_eq!(sound(2, 0.0, &[2.0, -2.0]), [1.0, -1.0]);
        assert_eq!(sound(2, 0.0, &[-0.0, 1.0]).map(f32::to_bits), [0, 0x3F80_0000]);
        assert!(sound(2, 0.0, &[f32::NAN, 0.0])[0].is_nan());
        for (level, heard) in [(0.5, 0.25), (0.0, 0.5), (-1.0, 0.5), (1.5, 0.5), (1.0, 0.5), (f32::NAN, 0.5)] {
            assert_eq!(sound(2, level, &[0.5, 0.5]), [heard; 2], "{level}");
        }
    }

    #[test]
    fn ports_are_added_and_then_cut() {
        let (memory, output) = playing();
        output.set_device(true);
        open(&output, &memory, [2, 16], 0.0).unwrap();
        output.port_start(1).unwrap();
        // 0.75 + 0.75 - 0.75 is not cut on the way.
        for i in 0..BLOCK as u32 {
            memory.write_u32(RING + 0x20 * i, 1.5f32.to_bits());
            memory.write_u32(RING + PORT_SIZE + 8 * i, (-0.75f32).to_bits());
        }
        output.pump(&memory, 0);
        let mut out = [0.0; 512];
        output.read(&mut out);
        assert!(out.chunks(2).all(|frame| frame == [0.75, 0.0]));
    }

    // ---- the library ----

    #[test]
    fn a_port_says_where_its_ring_is() {
        let (memory, output) = playing();
        let words = |number| {
            let result = output.port_config(&memory, number, CONFIG);
            (result, [0, 4, 8, 12, 16, 20, 24, 28].map(|offset| memory.read_u32(CONFIG + offset)))
        };
        assert_eq!(words(0), (Ok(()), [RING + INDEX, 2, 0, 8, 0, 8, 0x1_0000, RING]));
        output.port_stop(0).unwrap();
        assert_eq!(words(0).1[1], 1);
        memory.write_u32(RING + 0x400, 5);
        memory.write_u64(RING + INDEX, 3);
        open(&output, &memory, [2, 32], 0.0).unwrap();
        assert_eq!(memory.read_u32(NUMBER), 1);
        assert_eq!(words(1), (Ok(()), [RING + PORT_SIZE + INDEX, 1, 0, 2, 0, 32, 0x1_0000, RING + PORT_SIZE]));
        output.port_close(0).unwrap();
        assert_eq!(words(0), (Err(Error::NotOpen), [0; 8]));
        // The first free one again, and as good as new.
        open(&output, &memory, [8, 8], 0.0).unwrap();
        assert_eq!((memory.read_u32(NUMBER), memory.read_u32(RING + 0x400), index(&memory)), (0, 0, 0));
    }

    #[test]
    fn wrong_calls_say_so() {
        use Error::*;
        let (memory, output) = (SharedRam::new(0x1000), Box::new(AudioOutput::new(0x800)));
        assert_eq!(output.quit(), Err(NotInitialized));
        assert_eq!(output.port_open(&memory, PARAMETERS, NUMBER), Err(NotInitialized));
        assert_eq!(output.port_config(&memory, 0, CONFIG), Err(NotInitialized));
        assert_eq!([output.port_start(0), output.port_stop(0), output.port_close(0)], [Err(NotInitialized); 3]);
        assert_eq!(output.init(), Ok(()));
        assert_eq!(output.init(), Err(AlreadyInitialized));
        for shape in [[1, 8], [6, 8], [8, 7], [8, 64], [1 << 32 | 8, 8]] {
            assert_eq!(open(&output, &memory, shape, 0.0), Err(Parameter));
        }
        assert_eq!(output.port_open(&memory, 0, NUMBER), Err(Parameter));
        assert_eq!(output.port_open(&memory, PARAMETERS, 0), Err(Parameter));
        assert_eq!([output.port_start(0), output.port_stop(8), output.port_close(u32::MAX)], [Err(NotOpen); 3]);
        let (memory, output) = playing();
        assert_eq!(output.port_start(0), Err(AlreadyRunning));
        assert_eq!(output.port_config(&memory, 0, 0), Err(Parameter));
        assert_eq!(output.port_stop(0), Ok(()));
        assert_eq!(output.port_stop(0), Err(NotRunning));
        assert_eq!(output.quit(), Ok(()));
        assert_eq!(output.port_start(0), Err(NotInitialized));
        assert_eq!(output.init(), Ok(()));
        assert_eq!(output.port_start(0), Err(NotOpen));
        assert_eq!(Error::NoFreePort as u32, 0x8031_0705);
        let many = SharedRam::new((RING + 8 * PORT_SIZE) as usize);
        (0..8).for_each(|_| open(&output, &many, [2, 8], 0.0).unwrap());
        assert_eq!(open(&output, &many, [2, 8], 0.0), Err(NoFreePort));
    }

    #[test]
    fn the_queue_keeps_the_order_across_threads() {
        let queue = Box::new(Queue::new());
        const BLOCKS: u32 = 2000;
        std::thread::scope(|threads| {
            threads.spawn(|| {
                for block in 0..BLOCKS {
                    while queue.frames() > QUEUE_FRAMES - BLOCK as u32 {
                        std::thread::yield_now();
                    }
                    queue.put(&std::array::from_fn(|i| (block * BLOCK as u32 + i as u32 / 2) as f32));
                }
            });
            let mut expected = 0;
            while expected < BLOCKS * BLOCK as u32 {
                let mut out = [-1.0; 2 * 100];
                let count = queue.take(&mut out);
                for (i, frame) in out.chunks(2).enumerate() {
                    if i < count {
                        assert_eq!(frame, [expected as f32; 2]);
                        expected += 1;
                    } else {
                        assert_eq!(frame, [0.0; 2]);
                    }
                }
            }
        });
        assert_eq!(queue.frames(), 0);
        // A full one takes nothing more, and what is dropped is not played.
        (0..9).for_each(|block| queue.put(&[block as f32; 512]));
        assert_eq!(queue.frames(), QUEUE_FRAMES);
        queue.drop_all();
        assert_eq!((queue.frames(), queue.take(&mut [1.0; 2])), (0, 0));
        queue.put(&[4.0; 512]);
        let mut out = [0.0; 2];
        assert_eq!((queue.take(&mut out), out), (1, [4.0; 2]));
    }

    // ---- B1 to B4 and B8: with the game's mixer in front ----

    // The mixer's variables, as in `audio_mgr`.
    const STATE: u32 = 0x78_E8E8;
    const MANAGER: u32 = 0x75_D260;
    fn set_up_mixer(memory: &SharedRam) {
        for (address, value) in [
            (0x83_3F90, 0), (0x6B_DC14, 8), (0x83_3F94, RING + INDEX), (0x83_3F98, 8), (0x83_3F9C, RING),
            (0x83_3FAC, 0x400), (0x83_4304, 1), (0x83_4400, 0), (STATE + 0x30, 0x0100_0000),
        ] {
            memory.write_u32(address, value);
        }
    }
    /// What the SPU program does: two blocks full of the packet's number.
    fn render(memory: &SharedRam, packet: u32) {
        let [cursor, blocks, ring, channels] = [0x4C, 0x50, 0x58, 0x5C].map(|offset| memory.read_u32(0x83_4100 + offset));
        assert_eq!((blocks, ring, channels), (8, RING, 8));
        for i in 0..2 * BLOCK as u32 * channels {
            memory.write_u32(ring + cursor * 0x400 * channels + 4 * i, (packet as f32).to_bits());
        }
    }
    fn context(stack: u32) -> PpuContext {
        let mut c = PpuContext::default();
        (c.gpr[1], c.gpr[2]) = (stack.into(), 0x6A_2EB8);
        c
    }

    /// The mixer thread on the host's made-up clock.
    struct Timeline {
        memory: SharedRam,
        output: Box<AudioOutput>,
        host: RefCell<Host>,
        /// What was in each block that was taken out of the ring.
        played: RefCell<Vec<u32>>,
        packets: Cell<u32>,
        render: u64,
    }
    impl Timeline {
        fn new(render: u64) -> Self {
            let (memory, output) = playing();
            set_up_mixer(&memory);
            Self { memory, output, host: RefCell::new(Host::new()), played: RefCell::default(), packets: Cell::new(0), render }
        }
        fn pass(&self, time: u64) {
            let mut host = self.host.borrow_mut();
            let until = host.now + time;
            while host.pump_at <= until {
                let now = host.pump_at;
                let block = f32::from_bits(self.memory.read_u32(RING + index(&self.memory) * 0x2000)) as u32;
                match self.output.pump(&self.memory, now) {
                    Pumped::Mixed => self.played.borrow_mut().push(block),
                    Pumped::LeftOut => unreachable!(),
                    Pumped::SleepUntil(due) => host.pump_at = due,
                }
            }
            host.now = until;
        }
        fn mix(&self) {
            let mut c = context(STACK);
            audio_mgr::signal_spu(&mut c, &self.memory, self, self);
            assert_ne!(c.gpr[3], 0);
        }
    }
    impl System for Timeline {
        fn timebase(&self) -> u64 { unreachable!() }
        fn syscall(&self, c: &mut PpuContext) {
            assert_eq!(c.gpr[11], 0x8D);
            self.pass(c.gpr[3] * 1000);
        }
    }
    impl GuestCalls for Timeline {
        fn indirect(&self, _: &mut PpuContext) { unreachable!() }
        fn original(&self, _: &mut PpuContext, _: u32) { unreachable!() }
        fn direct(&self, _: &mut PpuContext, address: u32) {
            if address == 0x5A_D738 {
                self.pass(self.render);
                self.packets.set(self.packets.get() + 1);
                render(&self.memory, self.packets.get());
            }
        }
    }
    /// 60 packets, with a pause before the 21st: until it is due and `late`, or as
    /// long as `stall`. Returns what each block had, from the first sound on.
    fn sixty_packets(late: Option<u64>, stall: u64) -> Vec<u32> {
        let timeline = Timeline::new(MILLISECOND);
        for packet in 0..60 {
            if packet == 20 {
                while late.is_some() && timeline.played.borrow().len() < 2 * packet + 2 {
                    timeline.pass(1000);
                }
                timeline.pass(late.unwrap_or(stall));
            }
            timeline.mix();
        }
        timeline.pass(100 * MILLISECOND);
        let played = timeline.played.take();
        assert_eq!(played.iter().position(|&block| block != 0), Some(8), "the first sound");
        let sound: Vec<_> = played.iter().copied().filter(|&block| block != 0).collect();
        assert_eq!(sound, (0..120).map(|i| i / 2 + 1).collect::<Vec<_>>(), "all of it, in order");
        let last = played.iter().rposition(|&block| block != 0).unwrap();
        played[8..=last].to_vec()
    }
    fn silent(played: &[u32]) -> usize {
        played.iter().filter(|&&block| block == 0).count()
    }

    #[test]
    fn b1_sixty_packets_have_no_gap() {
        assert_eq!(silent(&sixty_packets(None, 0)), 0);
    }
    #[test]
    fn b2_a_thread_can_be_late_by_32_milliseconds() {
        for late in [0, 5, 16, 25, 30, 31] {
            assert_eq!(silent(&sixty_packets(Some(late * MILLISECOND), 0)), 0, "{late}");
        }
    }
    #[test]
    fn b3_later_costs_a_whole_ring() {
        for late in [33, 40, 60, 73] {
            let played = sixty_packets(Some(late * MILLISECOND), 0);
            assert_eq!(played[40..48], [0; 8], "{late}");
            assert_eq!(silent(&played), 8, "{late}");
        }
    }
    #[test]
    fn b4_a_stall_of_86_milliseconds_costs_two() {
        assert_eq!(silent(&sixty_packets(None, 86 * MILLISECOND)), 16);
    }

    /// The whole game, as far as its audio goes, on real threads and a real clock.
    struct Game {
        memory: SharedRam,
        output: Box<AudioOutput>,
        calls: Mutex<Vec<&'static str>>,
        packets: AtomicU32,
        /// Rounds that began when the thread had been told to stop: the flag can come
        /// right after it was looked at.
        late_rounds: AtomicU32,
        ended: AtomicBool,
    }
    impl Game {
        fn say(&self, what: &'static str) {
            self.calls.lock().unwrap().push(what);
        }
    }
    impl System for Game {
        fn timebase(&self) -> u64 { unreachable!() }
        fn syscall(&self, c: &mut PpuContext) {
            match c.gpr[11] {
                0x8D => std::thread::sleep(Duration::from_micros(c.gpr[3])),
                0x2C => {
                    while !self.ended.load(Ordering::Acquire) {
                        std::thread::sleep(Duration::from_micros(100));
                    }
                    self.say("join");
                    c.gpr[3] = 0;
                }
                other => panic!("system call {other:#x}"),
            }
        }
    }
    impl GuestCalls for Game {
        fn indirect(&self, _: &mut PpuContext) { unreachable!() }
        fn original(&self, _: &mut PpuContext, _: u32) { unreachable!() }
        fn direct(&self, c: &mut PpuContext, address: u32) {
            let port = c.gpr[3] as u32;
            match address {
                0x4F_DA6C => {
                    if self.memory.read_u8(MANAGER + 0x798) != 0 {
                        self.late_rounds.fetch_add(1, Ordering::Relaxed);
                    }
                    audio_mgr::signal_spu(c, &self.memory, self, self);
                }
                0x4F_BF40 => audio_mgr::generate_callbacks(c, &self.memory, self, self),
                0x5A_D738 => render(&self.memory, self.packets.fetch_add(1, Ordering::Relaxed) + 1),
                0x5A_D058 => self.output.port_start(port).unwrap(),
                0x5A_D018 => {
                    self.output.port_stop(port).unwrap();
                    self.say("PortStop");
                }
                0x4F_D6F8 => {
                    // The ring is only the game's now. Nobody clears this.
                    (0..0x1_0000).step_by(4).for_each(|at| self.memory.write_u32(RING + at, 0x1234_5678));
                    self.memory.write_u64(RING + INDEX, 99);
                    std::thread::sleep(Duration::from_millis(20));
                    self.say("SystemClose");
                }
                0x2B_7B40 => self.say("free"),
                0x5A_CFF8 => {
                    assert!((0..0x1_0000).step_by(4).all(|at| self.memory.read_u32(RING + at) == 0x1234_5678));
                    assert_eq!(index(&self.memory), 99);
                    self.output.port_close(port).unwrap();
                    self.say("PortClose");
                }
                0x5A_D078 => {
                    self.output.quit().unwrap();
                    self.say("Quit");
                }
                _ => {}
            }
        }
    }

    #[test]
    fn b8_the_thread_ends_within_a_round() {
        for has_device in [false, true] {
            let (memory, output) = playing();
            output.port_stop(0).unwrap(); // the thread starts it
            set_up_mixer(&memory);
            memory.write_u8(MANAGER + 0x799, 1);
            let game = Game { memory, output, calls: Mutex::default(), packets: AtomicU32::new(0), late_rounds: AtomicU32::new(0), ended: AtomicBool::new(false) };
            game.output.set_device(has_device); // one that never asks
            let done = AtomicBool::new(false);
            std::thread::scope(|threads| {
                threads.spawn(|| {
                    let start = Instant::now();
                    while !done.load(Ordering::Acquire) {
                        if let Pumped::SleepUntil(due) = game.output.pump(&game.memory, start.elapsed().as_nanos() as u64) {
                            std::thread::sleep(Duration::from_nanos(due).saturating_sub(start.elapsed()));
                        }
                    }
                });
                threads.spawn(|| {
                    let mut c = context(STACK);
                    c.gpr[3] = (MANAGER + 0x790).into();
                    audio_mgr::mixer_thread_run(&mut c, &game.memory, &game, &game);
                    assert_eq!(c.gpr[3], 0);
                    game.memory.write_u8(MANAGER + 0x799, 0);
                    game.ended.store(true, Ordering::Release);
                });
                while game.packets.load(Ordering::Relaxed) < 6 {
                    std::thread::sleep(Duration::from_millis(1));
                }
                let mut c = context(2 * STACK);
                c.gpr[3] = MANAGER.into();
                audio_mgr::destructor(&mut c, &game.memory, &game, &game);
                done.store(true, Ordering::Release);
            });
            assert!(game.late_rounds.load(Ordering::Relaxed) <= 1);
            let calls = game.calls.into_inner().unwrap();
            assert_eq!(calls, ["PortStop", "join", "SystemClose", "free", "PortClose", "Quit"], "{has_device}");
        }
    }
}
