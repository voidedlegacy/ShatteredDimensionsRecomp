//! The jobs that change words other threads change too: many at the same time, with
//! the processor's own atomic instructions, and through the port's functions beside
//! the recompiled jobs. No update may get lost, and a guard that reaches zero has to
//! wake its job chain once.
mod support;
use shattered_spurs as imp;

use imp::guest::{Direct, Guest};
use imp::host::{Descriptor, Host, Line, Mailboxes};
use imp::local_store::LocalStore;
use imp::transfer::{Refused, Transfer, Transfers};
use imp::{job_1744c81f, job_659a236b, job_8ba47f48};
use support::cases;
use support::oracle::Image;

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::SeqCst};
use std::sync::{Barrier, Mutex};

const THREADS: u32 = 8;
const SIZE: usize = 0x1000;
/// Addresses in the shared memory. The second of these words is in the same line.
const COUNTER: u32 = 0x100;
const NEIGHBOR: u32 = 0x104;
const GUARD: u32 = 0x200;
const CHAIN: u32 = 0x280;
const SPURS: u32 = 0x300;

/// Guest memory that all threads use.
struct Shared {
    base: *mut u8,
    /// How often a thread had to try again because another one was faster.
    races: AtomicU64,
    _lines: Vec<Line>,
}
// SAFETY: it is only used through atomic instructions, or under the oracle's lock.
unsafe impl Send for Shared {}
// SAFETY: as above.
unsafe impl Sync for Shared {}
impl Shared {
    fn new() -> Self {
        let mut lines = vec![Line([0; 128]); SIZE / 128];
        Self { base: lines.as_mut_ptr().cast(), races: AtomicU64::new(0), _lines: lines }
    }
    fn guest(&self) -> Guest {
        // SAFETY: as large as said, aligned to 128, and shared as `Guest` wants it.
        unsafe { Guest::new(self.base, SIZE as u64) }
    }
    fn at(&self, address: u32) -> &AtomicU32 {
        // SAFETY: inside the memory and aligned.
        unsafe { AtomicU32::from_ptr(self.base.add(address as usize).cast()) }
    }
    fn word(&self, address: u32) -> u32 {
        u32::from_be(self.at(address).load(SeqCst))
    }
    fn set(&self, address: u32, value: u32) {
        self.at(address).store(value.to_be(), SeqCst);
    }
}

fn descriptor(words: &[(usize, u32)]) -> Descriptor {
    let mut bytes = [0; 128];
    for (at, word) in words {
        bytes[*at..at + 4].copy_from_slice(&word.to_be_bytes());
    }
    Descriptor(bytes)
}

/// How to change a line.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    /// With atomic instructions.
    Atomic,
    /// Under the lock of the recompiled jobs.
    #[cfg(have_recompiled)]
    Locked,
}
/// Counts events, and changes of the line of the SPURS object.
struct Counting<'a> {
    direct: Direct,
    way: Way,
    shared: &'a Shared,
    events: &'a AtomicU64,
    wakes: &'a AtomicU64,
}
impl Transfers for Counting<'_> {
    fn transfer(&mut self, _: &mut LocalStore, _: Transfer) -> Result<(), Refused> { unreachable!("these jobs have none") }
    fn publish(&mut self, _: &mut LocalStore, _: Transfer) -> Result<(), Refused> { unreachable!("these jobs have none") }
    fn wait(&mut self, _: u32) {}
    fn acknowledge_stall(&mut self, _: u32) {}
    fn ring_is_full(&mut self, _: u32) {}
}
impl Host for Counting<'_> {
    fn peek(&self, _: u32, _: &mut [u8]) -> Option<()> { unreachable!("these jobs do not look ahead") }
    fn get_line(&mut self, address: u32) -> Result<Line, Refused> {
        match self.way {
            Way::Atomic => self.direct.get_line(address),
            // SAFETY: a line of the shared memory.
            #[cfg(have_recompiled)]
            Way::Locked => Ok(Line(unsafe { support::oracle::get_line(self.shared.base.add(address as usize & !127)) })),
        }
    }
    fn put_line(&mut self, address: u32, before: &Line, after: &Line) -> Result<bool, Refused> {
        let stored = match self.way {
            Way::Atomic => self.direct.put_line(address, before, after)?,
            // SAFETY: as above.
            #[cfg(have_recompiled)]
            Way::Locked => unsafe {
                support::oracle::put_line(self.shared.base.add(address as usize & !127), &before.0, &after.0)
            },
        };
        if !stored {
            self.shared.races.fetch_add(1, SeqCst);
        }
        if stored && address & !127 == SPURS {
            self.wakes.fetch_add(1, SeqCst);
        }
        Ok(stored)
    }
    fn mailboxes(&mut self) -> Option<&mut dyn Mailboxes> { Some(self) }
}
impl Mailboxes for Counting<'_> {
    fn waiting(&mut self) -> u32 { 0 }
    fn send(&mut self, value: u32) { assert_eq!(value, 0) }
    fn interrupt(&mut self, value: u32) {
        assert_eq!(value, 5 << 24);
        self.events.fetch_add(1, SeqCst);
    }
    fn receive(&mut self) -> u32 { 0 }
}

/// Runs `f` on all threads at once, with their numbers.
fn together(f: impl Fn(u32) + Sync) {
    let start = Barrier::new(THREADS as usize);
    std::thread::scope(|scope| {
        for i in 0..THREADS {
            let (f, start) = (&f, &start);
            scope.spawn(move || {
                start.wait();
                f(i);
            });
        }
    });
}

/// Runs a job on the thread with this number. Adds its events, and how often it
/// changed the SPURS object. Returns r3.
type Run<'a> = &'a (dyn Fn(u32, Image, &Descriptor, &AtomicU64, &AtomicU64) -> u32 + Sync);

/// The end of each test: it only says something if threads got in each other's way.
fn report(shared: &Shared, what: &str) {
    let races = shared.races.load(SeqCst);
    println!("{what}, {THREADS} threads: all right, {races} times another thread was faster");
    assert!(races > 0);
}

/// Half of the threads store to one word, half to its neighbor, and no value twice.
/// The next store has to see each value, but for the last ones.
fn stores(shared: &Shared, run: Run) {
    let each = cases(400_000) as u32;
    let none = AtomicU64::new(0);
    let words = [COUNTER, NEIGHBOR];
    words.iter().for_each(|&word| shared.set(word, 0));
    let seen: Vec<AtomicU32> = (0..=each * THREADS).map(|_| AtomicU32::new(0)).collect();
    together(|i| {
        for value in 1 + each * i..=each * (i + 1) {
            let job = descriptor(&[(0x34, words[i as usize / 2 % 2]), (0x3C, value)]);
            seen[run(i, Image::Store, &job, &none, &none) as usize].fetch_add(1, SeqCst);
        }
    });
    for word in words {
        seen[shared.word(word) as usize].fetch_add(1, SeqCst);
    }
    // Both words began with 0.
    assert_eq!(seen[0].load(SeqCst), 2);
    assert!(seen[1..].iter().all(|n| n.load(SeqCst) == 1), "a store got lost, or was seen twice");
    report(shared, &format!("{} stores", each * THREADS));
}

/// All count the same word. Each has to see a count of its own.
fn counts(shared: &Shared, run: Run) {
    let each = cases(400_000) as u32;
    let (events, none) = (AtomicU64::new(0), AtomicU64::new(0));
    let start = u32::MAX - 1000; // over the edge
    shared.set(COUNTER, start);
    shared.set(NEIGHBOR, 7);
    let counted: Vec<AtomicU32> = (0..each * THREADS).map(|_| AtomicU32::new(0)).collect();
    let job = descriptor(&[(0x34, COUNTER), (0x3C, 5)]);
    together(|i| {
        for _ in 0..each {
            let before = run(i, Image::Count, &job, &events, &none);
            counted[before.wrapping_sub(start) as usize].fetch_add(1, SeqCst);
        }
    });
    assert_eq!(shared.word(COUNTER), start.wrapping_add(each * THREADS));
    assert_eq!(shared.word(NEIGHBOR), 7);
    assert!(counted.iter().all(|n| n.load(SeqCst) == 1), "two jobs saw the same count");
    assert_eq!(events.load(SeqCst), u64::from(each * THREADS));
    report(shared, &format!("{} counts", each * THREADS));
}

/// Guards of one count for each thread, and one job too many: one wakes the chain,
/// one gets an error. Half of the rounds wake by signal, half by ready count.
fn guards(shared: &Shared, run: Run) {
    let rounds = cases(20_000) as u32;
    let (none, wakes, errors) = (AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0));
    let wrong = Mutex::new(vec![]);
    let ring = Barrier::new(THREADS as usize);
    let job = descriptor(&[(0x34, GUARD)]);
    shared.set(GUARD + 0x0C, CHAIN);
    shared.set(GUARD + 0x10, 9); // how many SPUs
    shared.set(GUARD + 0x30, 1);
    together(|i| {
        for round in 0..rounds {
            if ring.wait().is_leader() {
                shared.set(GUARD, THREADS - 1);
                shared.set(CHAIN + 0x2C, if round % 2 == 0 { 0x03_0000 } else { 0x01_0000 }); // the version
                shared.set(CHAIN + 0x74, if round % 4 == 0 { 20 } else { 0 }); // the workload
                (0..32).for_each(|k| shared.set(SPURS + 4 * k, 0));
                wakes.store(0, SeqCst);
                errors.store(0, SeqCst);
            }
            ring.wait();
            match run(i, Image::Guard, &job, &none, &wakes) {
                0 => {}
                job_659a236b::ERROR_STAT => _ = errors.fetch_add(1, SeqCst),
                other => wrong.lock().unwrap().push((round, (other, 0, 0, [0; 3]))),
            }
            if ring.wait().is_leader() {
                let [count, ready, low, high] = [GUARD, SPURS, SPURS + 0x70, SPURS + 0x78].map(|at| shared.word(at));
                let right = match round % 4 {
                    0 => [0, 0, 0x0800_0000],
                    2 => [0, 0x8000_0000, 0],
                    _ => [0x0900_0000, 0, 0],
                };
                let ended = (count, errors.load(SeqCst), wakes.load(SeqCst), [ready, low, high]);
                // No panic here: the other threads would wait for this one.
                if ended != (0, 1, 1, right) {
                    wrong.lock().unwrap().push((round, ended));
                }
            }
        }
    });
    let wrong = wrong.into_inner().unwrap();
    assert!(wrong.is_empty(), "round, (count, errors, wakes, [ready, low, high]): {:X?}", &wrong[..wrong.len().min(5)]);
    report(shared, &format!("{rounds} guards"));
}

fn rust(way: Way, shared: &Shared, image: Image, d: &Descriptor, events: &AtomicU64, wakes: &AtomicU64) -> u32 {
    let host = &mut Counting { direct: Direct(shared.guest()), way, shared, events, wakes };
    match image {
        Image::Store => job_8ba47f48::run(d, host),
        Image::Count => job_1744c81f::run(d, host),
        _ => job_659a236b::run(d, SPURS, host),
    }.unwrap()
}

#[test]
fn stores_with_atomic_instructions() {
    let shared = &Shared::new();
    stores(shared, &|_, image, d, events, wakes| rust(Way::Atomic, shared, image, d, events, wakes));
}
#[test]
fn counts_with_atomic_instructions() {
    let shared = &Shared::new();
    counts(shared, &|_, image, d, events, wakes| rust(Way::Atomic, shared, image, d, events, wakes));
}
#[test]
fn guards_with_atomic_instructions() {
    let shared = &Shared::new();
    guards(shared, &|_, image, d, events, wakes| rust(Way::Atomic, shared, image, d, events, wakes));
}

/// Half of the threads run the recompiled jobs, the others Rust under its lock.
#[cfg(have_recompiled)]
mod mixed {
    use super::*;
    use std::cell::RefCell;
    use support::oracle::{Mode, Others, call_shared, image as program};
    use support::store;

    fn recompiled(mode: &Mode, shared: &Shared, image: Image, d: &Descriptor, events: &AtomicU64, wakes: &AtomicU64) -> u32 {
        const CONTEXT: u32 = 0x3_FBC0;
        const DESCRIPTOR: u32 = 0x3_FC00;
        thread_local! { static STATE: RefCell<Option<(Image, support::Store, Vec<u8>)>> = const { RefCell::new(None) }; }
        STATE.with_borrow_mut(|state| {
            if state.as_ref().is_none_or(|state| state.0 != image) {
                *state = Some((image, store(), program(image)));
            }
            let (_, ls, program) = state.as_mut().unwrap();
            ls[..program.len()].copy_from_slice(program);
            ls[DESCRIPTOR as usize..][..128].copy_from_slice(&d.0);
            ls[0x1C4..0x1C8].copy_from_slice(&SPURS.to_be_bytes());
            ls[CONTEXT as usize + 0x24..][..4].copy_from_slice(&20u32.to_be_bytes());
            // SAFETY: as large as said; everybody else uses it under the same lock.
            let (outcome, result) = unsafe {
                call_shared(image, mode, ls, shared.base, SIZE, Others::default(), 0, [CONTEXT, DESCRIPTOR, 0, 0, 0, 0], 0x7FE0, 1, None)
            };
            assert_eq!(outcome.why, 0);
            events.fetch_add(outcome.log.iter().filter(|t| t.command == 0xF04 && t.tag == 5 << 24).count() as u64, SeqCst);
            wakes.fetch_add(outcome.log.iter().any(|t| t.command == 0xB4 && t.address == SPURS).into(), SeqCst);
            result
        })
    }
    fn with_both(test: fn(&Shared, Run)) {
        let (mode, shared) = (Mode::enter(true), &Shared::new());
        test(shared, &|i, image, d, events, wakes| {
            if i % 2 == 0 {
                recompiled(&mode, shared, image, d, events, wakes)
            } else {
                rust(Way::Locked, shared, image, d, events, wakes)
            }
        });
    }
    #[test]
    fn stores_beside_the_recompiled_job() {
        with_both(stores);
    }
    #[test]
    fn counts_beside_the_recompiled_job() {
        with_both(counts);
    }
    #[test]
    fn guards_beside_the_recompiled_job() {
        with_both(guards);
    }
}
