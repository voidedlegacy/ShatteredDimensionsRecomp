//! The test of the tests: a second copy of the library's modules, with one
//! deliberate error at a time. The comparisons of `kernels.rs` and `job.rs` have to
//! notice every one of them, in every form of the code that has it.
#![cfg(have_recompiled)]
#![allow(dead_code, clippy::duplicate_mod)]

include!("support/modules.rs");
mod support;

use fault::Fault;
use job_84ab28ab::{Backend, Options, Transfer, run};
use local_store::LocalStore;
use rsx_words::Words;
use support::generate::*;
use support::oracle::{Mode, call, program};
use support::{Kernel, Logged, Random, Store, backends, cases, parallel, slot_words};

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// Whether a form of the code has this error in it at all.
fn applies(fault: Fault, backend: Backend) -> bool {
    use Fault::*;
    match fault {
        PublishedHeadFirst => false, // has a test of its own
        RoundToNearest | ProductRoundedFirst | NegativeZeroKept | ExtendedRangeIsInfinity => backend == Backend::Scalar,
        NeonNoRangeCheck | NeonNoInputCheck | NeonSignedZero | NeonHostRounding => backend == Backend::Neon,
        _ => true,
    }
}

/// How often each error was noticed so far, by form.
struct Seen(Vec<[AtomicU32; 2]>);
impl Seen {
    fn new() -> Self {
        Self(Fault::ALL.iter().map(|_| Default::default()).collect())
    }
    /// The errors to try: those that were not seen three times yet.
    fn open(&self) -> impl Iterator<Item = (Fault, Backend)> {
        Fault::ALL.iter().flat_map(|&fault| backends().iter().map(move |&backend| (fault, backend))).filter(|&(fault, backend)| {
            applies(fault, backend) && self.0[fault as usize][backend as usize].load(Ordering::Relaxed) < 3
        })
    }
    fn add(&self, fault: Fault, backend: Backend) {
        self.0[fault as usize][backend as usize].fetch_add(1, Ordering::Relaxed);
    }
    fn never(&self) -> Vec<(Fault, Backend)> {
        self.open().filter(|&(fault, backend)| self.0[fault as usize][backend as usize].load(Ordering::Relaxed) == 0).collect()
    }
}

fn kernels(seen: &Seen, program: &Store, mode: &Mode) {
    let backgrounds = backgrounds(program);
    let [wrong] = parallel(cases(14 * 2000).max(14 * 100), |i| {
        let kernel = Kernel::ALL[i as usize % 14];
        let case = kernel_case(&mut Random::new(i ^ 77 << 40), &backgrounds[i as usize / 14 % 4], kernel);
        let mut right = case.ls.clone();
        call(mode, &mut right, &mut [], (!0, 0, 0), kernel.entry(), [S, case.slot_at, 0, 0, 0, 0], STACK, i as u32, None);
        let differs = |fault, backend| {
            let (mut ls, mut slot) = (case.ls.clone(), case.slot);
            with(fault, || kernel.run(backend, &mut LocalStore(&mut ls), &case.frame, &mut slot));
            put(&mut ls, case.slot_at, &slot_words(&slot));
            ls[..COMPARED] != right[..COMPARED]
        };
        seen.open().filter(|&(fault, backend)| differs(Some(fault), backend)).for_each(|(fault, backend)| seen.add(fault, backend));
        [backends().iter().filter(|&&backend| differs(None, backend)).count() as u64]
    });
    assert_eq!(wrong, 0, "without an error, all is equal");
}

fn jobs(seen: &Seen, program: &Store, mode: &Mode) {
    /// What a reader of guest memory can tell, and the order it came in.
    fn result(case: &JobCase, memory: &[u8], log: Vec<Transfer>) -> (Vec<Transfer>, Vec<u8>) {
        let mut bytes = memory[HOLES as usize..HOLES as usize + 0x1000].to_vec();
        let _ = case;
        for t in log.iter().filter(|t| t.command < support::STALL && !t.is_get()) {
            bytes.extend(memory.get(t.address as usize..(t.address + t.size) as usize).unwrap_or(&[]));
        }
        (log, bytes)
    }
    let edge: Wanted = Wanted {
        write_position: Some(|size| 0x80_0000 - size), read_position: Some(|_, _| 0x80_0000), enough_output: true, ..Wanted::default()
    };
    let equal = Wanted {
        write_position: Some(|_| 0x1000), read_position: Some(|write, size| write + size), reads_until_free: Some(1),
        enough_output: true, ..Wanted::default()
    };
    let hidden = Wanted { segments: Some(3), hidden: Some(|i| i == 1), cull: Some(1), enough_output: true, ..Wanted::default() };
    let large = Wanted { segments: Some(1), size: Some((384, 3000)), enough_output: true, ..Wanted::default() };
    let any = Wanted { enough_output: true, ..Wanted::default() };
    let kinds = [any, edge, equal, hidden, large];
    thread_local! { static MEMORY: std::cell::RefCell<Vec<u8>> = std::cell::RefCell::new(memory()); }
    let [ran, wrong] = parallel(cases(10_000).max(200), |i| {
        let Some(case) = job_case(&mut Random::new(i ^ 78 << 40), program, &kinds[i as usize % 5], true) else { return [0; 2] };
        MEMORY.with_borrow_mut(|memory| {
            load(memory, &case);
            let mut ls = case.ls.clone();
            let arguments = [case.entry.context, case.entry.descriptor, 0, 0, 0, 0];
            let outcome = call(mode, &mut ls, memory, case.watch, 0x38, arguments, case.entry.stack, i as u32, None);
            let right = result(&case, memory, outcome.log);
            let mut differs = |fault, backend| {
                load(memory, &case);
                let mut ls = case.ls.clone();
                let mut logged = Logged::new(memory);
                (logged.watch, logged.reads, logged.value) = case.watch;
                let options = Options { backend, float_rz: true, overflow_like_original: true };
                let ended = with(fault, || run(&mut LocalStore(&mut ls), case.entry, &mut logged, options));
                let log = logged.log;
                ended.is_err() || result(&case, memory, log) != right
            };
            let open: Vec<_> = seen.open().collect();
            open.into_iter().filter(|&(fault, backend)| differs(Some(fault), backend)).for_each(|(fault, backend)| seen.add(fault, backend));
            [1, backends().iter().filter(|&&backend| differs(None, backend)).count() as u64]
        })
    });
    assert!(ran > 0);
    assert_eq!(wrong, 0, "without an error, all is equal");
}

/// Draws with more indices than a whole job can have.
fn draw_words(seen: &Seen, program: &Store, mode: &Mode) {
    for i in 0..40 {
        let mut random = Random::new(i);
        let (indices, offset) = (0x7_FF00 * (1 + random.below(3)) + random.below(400), 2 * random.below(0x1000_0000));
        let mut right = program.clone();
        put(&mut right, S, &[SCRATCH; 3]);
        let before = right.clone();
        call(mode, &mut right, &mut [], (!0, 0, 0), 0x5188, [S, 5, indices, 1, 0, offset], STACK, i as u32, None);
        let differs = |fault| {
            let mut ls = before.clone();
            let mut store = LocalStore(&mut ls);
            let mut words = Words::new(&mut store, SCRATCH);
            with(fault, || words.draw(indices, offset));
            let end = words.at;
            put(&mut ls, S + 8, &[end]);
            ls[..COMPARED] != right[..COMPARED]
        };
        assert!(!differs(None), "without an error, all is equal");
        seen.open().filter(|&(fault, _)| differs(Some(fault))).for_each(|(fault, backend)| seen.add(fault, backend));
    }
}

#[test]
fn every_error_is_noticed() {
    let (program, mode, seen) = (program(), Mode::enter(true), Seen::new());
    let injected: usize = seen.open().count();
    kernels(&seen, &program, &mode);
    draw_words(&seen, &program, &mode);
    let after_kernels = seen.never().len();
    jobs(&seen, &program, &mode);
    let never = seen.never();
    println!(
        "{} errors, {injected} with their forms: {} noticed by kernels and draw words, {} more by whole jobs, never: {never:?}",
        Fault::ALL.len() - 1, injected - after_kernels, after_kernels - never.len());
    assert!(never.is_empty());
}

/// The first 8 bytes stored before the rest: a waiting thread has to catch it, and
/// never may with the right order.
#[test]
fn a_head_stored_first_is_noticed() {
    #[repr(align(128))]
    struct Block([u8; 0x4000]);
    let caught = |fault: Option<Fault>, tries: u64| {
        let mut block = Block([0; 0x4000]);
        let shared = AtomicU64::new(block.0.as_mut_ptr() as u64);
        let round = AtomicU64::new(0);
        std::thread::scope(|scope| {
            let reader = scope.spawn(|| {
                let base = shared.load(Ordering::Relaxed) as *mut u8;
                for i in 1..=tries {
                    // SAFETY: aligned, alive, and only used as atomics here.
                    let word = |at: usize| unsafe { AtomicU64::from_ptr(base.add(at).cast()) };
                    while word(0).load(Ordering::Acquire) != i {
                        std::hint::spin_loop();
                    }
                    let part = word(0x3FF8).load(Ordering::Relaxed) != i;
                    round.store(i, Ordering::Release);
                    if part { return i }
                }
                0
            });
            // SAFETY: as large as said; the reader only looks.
            let guest = unsafe { guest::Guest::new(shared.load(Ordering::Relaxed) as *mut u8, 0x4000) };
            for i in 1..=tries {
                let bytes: Vec<u8> = i.to_ne_bytes().repeat(0x800);
                with(fault, || guest.publish(0, &bytes)).unwrap();
                while round.load(Ordering::Acquire) != i && !reader.is_finished() {
                    std::hint::spin_loop();
                }
                if reader.is_finished() { break }
            }
            reader.join().unwrap()
        })
    };
    let tries = cases(20_000);
    assert_eq!(caught(None, tries), 0, "the right order");
    let first = caught(Some(Fault::PublishedHeadFirst), 100_000);
    println!("right order: {tries} rounds without a part; head first: noticed in round {first}");
    assert!(first > 0);
}
