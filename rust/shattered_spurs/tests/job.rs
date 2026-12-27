//! The whole job: transfers in order, memory, the local store, and the state.
// Without the recompiled job or NEON, some of this has nothing to compare.
#![cfg_attr(not(all(have_recompiled, target_arch = "aarch64", feature = "neon")), allow(unused))]
mod support;
use shattered_spurs as imp;

use imp::ffi::{Callbacks, shattered_spurs_run_84ab28ab, shattered_spurs_run_84ab28ab_staged};
use imp::job_84ab28ab::{Backend, Error, Job, Options, Transfer, Transfers, run};
use imp::local_store::{LocalStore, SIZE};
use support::generate::*;
use support::oracle::{Mode, Outcome, call, program};
use support::{Logged, Random, STALL, Store, WAIT, backends, cases, first_difference, parallel, state_words, store};

use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};

const ENTRY: u32 = 0x38;

fn original(mode: &Mode, case: &JobCase, memory: &mut [u8], seed: u32) -> (Store, Outcome) {
    load(memory, case);
    let mut ls = case.ls.clone();
    let arguments = [case.entry.context, case.entry.descriptor, 0, 0, 0, 0];
    let outcome = call(mode, &mut ls, memory, case.watch, ENTRY, arguments, case.entry.stack, seed, None);
    (ls, outcome)
}
fn options(backend: Backend, float_rz: bool) -> Options {
    Options { backend, float_rz, overflow_like_original: true }
}
fn ours(case: &JobCase, memory: &mut [u8], options: Options) -> (Store, Result<Job, Error>, Vec<Transfer>, u32) {
    load(memory, case);
    let mut ls = case.ls.clone();
    let mut logged = Logged::new(memory);
    (logged.watch, logged.reads, logged.value) = case.watch;
    let result = run(&mut LocalStore(&mut ls), case.entry, &mut logged, options);
    let (log, full) = (logged.log, logged.full);
    (ls, result, log, full)
}

/// What differs between the two, if anything.
fn difference(case: &JobCase, right: &(Store, Outcome), right_memory: &[u8], ls: &Store, job: &Job, log: &[Transfer], memory: &[u8]) -> Option<String> {
    if let Some(i) = (0..log.len().max(right.1.log.len())).find(|&i| log.get(i) != right.1.log.get(i)) {
        return Some(format!("stack {:X}, transfer {i}: {:X?}, not {:X?}", case.entry.stack, log.get(i), right.1.log.get(i)));
    }
    for t in log.iter().filter(|t| t.command < STALL && !t.is_get()) {
        let range = t.address as usize..(t.address + t.size) as usize;
        if let Some(text) = first_difference(&right_memory[range.clone()], &memory[range]) {
            return Some(format!("memory after {t:X?}: {text}"));
        }
    }
    let mut state = LocalStoreCopy(&right.0);
    let block = case.entry.stack - 0x100;
    // `sent` is one byte; the original leaves the rest of its word as it was.
    let mask = |at: u32| if at == 0xF4 { 0xFF00_0000 } else { !0 };
    if let Some((at, word)) = state_words(job).into_iter().find(|&(at, word)| state.word(block + at) & mask(at) != word) {
        return Some(format!("state +{at:X}: {word:X}, not {:X}", state.word(block + at)));
    }
    first_difference(&right.0[..case.below_stack], &ls[..case.below_stack])
        .or_else(|| first_difference(&right.0[case.above_stack..0x3_FF00], &ls[case.above_stack..0x3_FF00]))
}
/// Reads words of a store that is only borrowed.
struct LocalStoreCopy<'a>(&'a Store);
impl LocalStoreCopy<'_> {
    fn word(&mut self, at: u32) -> u32 {
        u32::from_be_bytes(self.0[at as usize..][..4].try_into().unwrap())
    }
}

thread_local! {
    /// Two main memories for each worker: 11 MB each.
    static MEMORIES: RefCell<[Vec<u8>; 2]> = RefCell::new([memory(), memory()]);
}

/// Compares `count` random jobs like `wanted` with every backend. Returns what
/// kinds of jobs there were.
fn compare(name: &str, rz: bool, count: u64, wanted: &Wanted) -> [u64; 10] {
    let program = program();
    let mode = Mode::enter(rz);
    let totals: [u64; 10] = parallel(count, |i| {
        let mut random = Random::new(i ^ 99 << 40);
        let Some(case) = job_case(&mut random, &program, wanted, true) else { return [0; 10] };
        MEMORIES.with_borrow_mut(|[right_memory, memory]| {
            // Commands that do not fit into a hole of a given size: the original writes
            // past the end of its buffer, into its stack. `commands_that_do_not_fit`
            // has what Rust does.
            if wanted.hole.is_some() && ours(&case, memory, options(Backend::Scalar, rz)).1.err() == Some(Error::CommandsTooLong) {
                return [0; 10];
            }
            let right = original(&mode, &case, right_memory, i as u32);
            assert!(right.1.why == 0 && right.1.kept, "case {i} {}: the original stopped ({})", case.text, right.1.why);
            let mut wrong = 0;
            let mut full = 0;
            for &backend in backends() {
                let (ls, result, log, polled) = ours(&case, memory, options(backend, rz));
                full = polled;
                let text = match &result {
                    Ok(job) => difference(&case, &right, right_memory, &ls, job, &log, memory),
                    Err(error) => Some(format!("{error:?}")),
                };
                if let Some(text) = text {
                    eprintln!("{backend:?} case {i} {}: {text}", case.text);
                    wrong += 1;
                }
            }
            let log = &right.1.log;
            let puts = log.iter().filter(|t| t.command == 0x20).count();
            let state = LocalStoreCopy(&right.0).word(case.entry.stack - 0x100 + 0xF0);
            [
                1, wrong, (case.segments > 1).into(), log.iter().any(|t| t.address == READ_POSITION).into(), (full > 0).into(),
                (case.write_position + case.ring_size > 0x80_0000).into(), (state == 0).into(), case.output_too_small.into(),
                log.iter().any(|t| t.size > 0x4000).into(), (puts > 3).into(),
            ]
        })
    });
    println!(
        "{name}, float_rz={rz}: [jobs, wrong, several segments, ring full, still full, wrap, nothing visible, output too \
         small, over 16 KB, several PUTs] {totals:?}");
    assert_eq!(totals[1], 0);
    assert!(totals[0] > 0);
    totals
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled job")]
fn jobs_are_the_recompiled_ones() {
    for rz in [false, true] {
        let totals = compare("any job", rz, cases(60_000), &Wanted::default());
        assert!(totals.iter().enumerate().all(|(i, &n)| i == 1 || n > 0), "a kind of job never came up");
    }
}

/// J1 to J11 of the test matrix, each forced. The comparison is the same; what is
/// special about each is looked at on top.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled job")]
fn special_jobs() {
    let program = program();
    let any = || Wanted { enough_output: true, ..Wanted::default() };
    let log = |wanted: &Wanted, seed: u64| {
        let case = (seed..).find_map(|seed| job_case(&mut Random::new(seed), &program, wanted, true)).unwrap();
        let mut memory = memory();
        let (_, result, log, _) = ours(&case, &mut memory, options(Backend::Neon, true));
        (case, result.unwrap(), log, memory)
    };
    const RING: u32 = 0x80_0000;
    for rz in [false, true] {
        let n = cases(1_000);
        let check = |name: &str, wanted: &Wanted| compare(name, rz, n, wanted);

        let one = Wanted { segments: Some(1), ..any() };
        check("J1 one segment", &one);
        assert!(log(&one, 1).2.iter().all(|t| t.command >= STALL || t.tag != 10));

        let hidden = Wanted { segments: Some(3), hidden: Some(|i| i == 1), cull: Some(1), ..any() };
        check("J4 a segment without a visible triangle", &hidden);

        let nothing = Wanted { segments: Some(3), hidden: Some(|_| true), cull: Some(1), ..any() };
        let totals = check("J5 nothing visible", &nothing);
        assert!(totals[6] > 0);

        for (name, write) in [
            ("J6 ends exactly at the end of the ring", (|size| RING - size) as fn(u32) -> u32),
            ("J6 ends just after it", |size| RING - size + 128),
        ] {
            let wanted = Wanted { write_position: Some(write), read_position: Some(|_, _| RING), ..any() };
            check(name, &wanted);
            let (case, job, ..) = log(&wanted, 1);
            let wraps = case.write_position + case.ring_size > RING;
            assert_eq!(job.room.value, if wraps { case.ring_size } else { RING });
        }
        for reads in 0..4 {
            let wanted = Wanted {
                write_position: Some(|_| 0x1000), read_position: Some(|write, _| write + 128), reads_until_free: Some(reads), ..any()
            };
            check(&format!("J7 full for {reads} reads"), &wanted);
            let polls = log(&wanted, 1).2.iter().filter(|t| t.address == READ_POSITION && t.command == 0x40).count();
            assert_eq!(polls as u32, reads + 1);
        }
        let equal = Wanted {
            write_position: Some(|_| 0x1000), read_position: Some(|write, size| write + size), reads_until_free: Some(0), ..any()
        };
        check("J8 read position = new write position", &equal);
        assert!(log(&equal, 1).2.iter().any(|t| t.address == READ_POSITION), "it counts as full");

        for at in 0..8 {
            check(&format!("J9 hole {} bytes into a line", 16 * at), &Wanted { hole: Some((HOLES + 16 * at, 0x200)), ..any() });
        }
        for (job_type, stalls) in [(0x0100_0000, 1), (0xFEFF_FFFF, 0)] {
            let wanted = Wanted { segments: Some(2), job_type: Some(job_type), ..any() };
            check("J11 job type", &wanted);
            assert_eq!(log(&wanted, 1).2.iter().filter(|t| t.command == STALL).count(), stalls);
        }
        // Up to 384 vertices and 3000 triangles.
        let large = Wanted { segments: Some(1), size: Some((384, 3000)), ..any() };
        let totals = check("over 16 KB in one segment", &large);
        assert!(totals[8] > 0);
    }

    // J10, which the original can only do without a triangle: 128 bytes are not enough.
    let small = Wanted { hole: Some((HOLES, 128)), hidden: Some(|_| true), cull: Some(1), segments: Some(1), ..any() };
    compare("J10 a hole of 128 bytes", true, cases(1_000), &small);
    let log = (1..).find_map(|seed| {
        let case = job_case(&mut Random::new(seed), &program, &small, true)?;
        let (_, result, log, _) = ours(&case, &mut memory(), options(Backend::Neon, true));
        result.is_ok_and(|job| job.visible == 0).then_some(log)
    }).unwrap();
    assert_eq!(log.iter().map(|t| t.command).filter(|&c| c == 0x20 || c == 0x22).collect::<Vec<_>>(), [0x22]);
}

/// J12, and other jobs that have to be refused before anything is written.
#[test]
fn broken_jobs_are_refused() {
    let program = store();
    let wanted = Wanted { segments: Some(2), enough_output: true, ..Wanted::default() };
    let case = (1..).find_map(|seed| job_case(&mut Random::new(seed), &program, &wanted, true)).unwrap();
    let mut memory = memory();
    let mut refused = |change: &dyn Fn(&mut Store, u32, u32)| {
        let mut case_ls = case.ls.clone();
        let p = u32::from_be_bytes(case_ls[case.entry.context as usize..][..4].try_into().unwrap());
        change(&mut case_ls, p, p + 0x100);
        load(&mut memory, &case);
        let mut logged = Logged::new(&mut memory);
        (logged.watch, logged.reads, logged.value) = case.watch;
        let result = run(&mut LocalStore(&mut case_ls), case.entry, &mut logged, Options::default());
        let error = result.expect_err("it has to be refused");
        assert!(error.is_clean() && logged.log.is_empty(), "{error:?} after {} transfers", logged.log.len());
        error
    };
    let d = case.entry.descriptor;
    let word = |ls: &Store, at: u32| u32::from_be_bytes(ls[at as usize..][..4].try_into().unwrap());
    assert_eq!(refused(&|ls, _, _| { let size = word(ls, d + 0x18); put(ls, d + 0x18, &[size - 0x200]) }), Error::OutputTooSmall);
    assert_eq!(refused(&|ls, p, _| put(ls, p + 8, &[12])), Error::HoleTooSmall);
    assert_eq!(refused(&|ls, _, _| { let v = word(ls, d + 8); put(ls, d + 8, &[v & 0xFFFF_0000 | 24]) }), Error::MissingInput);
    assert_eq!(refused(&|ls, _, g| put(ls, g + 0x18, &[0])), Error::BadMesh);
    assert_eq!(refused(&|ls, _, g| put(ls, g + 0x18, &[1000])), Error::BadMesh);
    assert_eq!(refused(&|ls, _, g| put(ls, g + 0x24, &[6])), Error::BadMesh);
    assert_eq!(refused(&|ls, _, g| put(ls, g + 0x30, &[0x10_0000])), Error::BadMesh);
    assert_eq!(refused(&|ls, _, _| put(ls, case.entry.context + 0x20, &[0x3_F000])), Error::LocalStoreFull);
    // Any bytes at all: an error or a result, but no panic.
    let mut survived = 0;
    for seed in 0..cases(20_000) {
        let mut random = Random::new(seed);
        let mut ls = case.ls.clone();
        let p = word(&ls, case.entry.context);
        for _ in 0..1 + random.below(4) {
            let at = [p, p + 0x100, d][random.below(3) as usize] + 4 * random.below(24);
            let value = match random.below(3) { 0 => random.word(), 1 => 1 << random.below(32), _ => random.below(0x4_0000) };
            put(&mut ls, at, &[value]);
        }
        load(&mut memory, &case);
        let mut logged = Logged::new(&mut memory);
        (logged.watch, logged.reads, logged.value) = case.watch;
        let mut limited = Limited(logged, 0);
        survived += u64::from(run(&mut LocalStore(&mut ls), case.entry, &mut limited, Options::default()).is_ok());
    }
    println!("changed at random: {survived} still ran");
}
/// Gives up on a ring that never gets free.
struct Limited<'a>(Logged<'a>, u32);
impl Transfers for Limited<'_> {
    fn transfer(&mut self, ls: &mut LocalStore, t: Transfer) -> Result<(), imp::job_84ab28ab::Refused> {
        self.1 += 1;
        if self.1 > 5000 { Err(imp::job_84ab28ab::Refused) } else { self.0.transfer(ls, t) }
    }
    fn publish(&mut self, ls: &mut LocalStore, t: Transfer) -> Result<(), imp::job_84ab28ab::Refused> { self.0.transfer(ls, t) }
    fn wait(&mut self, _: u32) {}
    fn acknowledge_stall(&mut self, _: u32) {}
    fn ring_is_full(&mut self, _: u32) {}
}

/// Commands that do not fit into the hole: the mesh is not drawn, but the ring is
/// released, and nothing outside of the hole is written.
#[test]
fn commands_that_do_not_fit() {
    let wanted = Wanted { hole: Some((HOLES + 0x100, 128)), cull: Some(0), segments: Some(1), enough_output: true, ..Wanted::default() };
    let mut memory = memory();
    // Few arrays and few indices would fit. The original has no check at all.
    let (case, before) = (1..100).find_map(|seed| {
        let case = job_case(&mut Random::new(seed), &store(), &wanted, true)?;
        load(&mut memory, &case);
        let before = memory.clone();
        let (_, result, ..) = ours(&case, &mut memory, options(Backend::Scalar, false));
        (result.err() == Some(Error::CommandsTooLong)).then_some((case, before))
    }).expect("one of 100 meshes needs more than 128 bytes");
    let hole = (HOLES + 0x100) as usize;
    let words: Vec<u32> = memory[hole..hole + 128].chunks(4).map(|w| u32::from_be_bytes(w.try_into().unwrap())).collect();
    let wraps = case.write_position + case.ring_size > 0x80_0000;
    let end = if wraps { case.ring_size } else { case.write_position + case.ring_size };
    assert_eq!(words[..4], [0x0004_1D6C, (case.label & 0xFF) << 4, 0x0004_1D74, end]);
    assert!(words[4..].iter().all(|&word| word == 0));
    assert_eq!(memory[HOLES as usize..hole], before[HOLES as usize..hole]);
    assert_eq!(memory[hole + 128..hole + 0x400], before[hole + 128..hole + 0x400]);
}

/// Memory on a line of 128 bytes, as the port has it.
#[repr(align(128))]
#[derive(Clone, Copy)]
struct Line(#[allow(dead_code)] [u8; 128]);
fn aligned() -> Vec<Line> {
    vec![Line([0; 128]); MEMORY / 128]
}
fn as_bytes(lines: &mut [Line]) -> &mut [u8] {
    // SAFETY: a line is 128 bytes without padding.
    unsafe { std::slice::from_raw_parts_mut(lines.as_mut_ptr().cast(), lines.len() * 128) }
}

/// Counts what a C caller sees, and does the transfers in main memory.
struct Port<'a> {
    logged: Logged<'a>,
    ordered: u32,
}
unsafe extern "C" fn transfer(user: *mut c_void, ls: *mut u8, t: *const Transfer) -> i32 {
    // SAFETY: called with the `Port` of the test, a local store, and a transfer.
    let (port, ls, t) = unsafe { (&mut *user.cast::<Port>(), &mut *ls.cast::<[u8; SIZE]>(), *t) };
    port.logged.transfer(&mut LocalStore(ls), t).map_or(1, |()| 0)
}
unsafe extern "C" fn ordered_put(user: *mut c_void, ls: *mut u8, t: *const Transfer) -> i32 {
    // SAFETY: as above.
    unsafe {
        (*user.cast::<Port>()).ordered += 1;
        transfer(user, ls, t)
    }
}
unsafe extern "C" fn wait(user: *mut c_void, tags: u32) {
    // SAFETY: as above.
    unsafe { &mut *user.cast::<Port>() }.logged.wait(tags);
}
unsafe extern "C" fn acknowledge(user: *mut c_void, tag: u32) {
    // SAFETY: as above.
    unsafe { &mut *user.cast::<Port>() }.logged.acknowledge_stall(tag);
}

/// The C interface: from the descriptor, with and without callbacks, and on a
/// local store that is set up. All against the recompiled job after the runner's
/// staging, on the bytes that the runner clears as well.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled job")]
fn the_c_interface_is_the_recompiled_job() {
    let program = program();
    for rz in [false, true] {
        let mode = Mode::enter(rz);
        let count = cases(12_000);
        let wanted = Wanted { enough_output: true, ..Wanted::default() };
        let [jobs, wrong] = parallel(count, |i| {
            thread_local! { static LINES: RefCell<Vec<Line>> = RefCell::new(aligned()); }
            let Some(case) = job_case(&mut Random::new(i ^ 55 << 40), &program, &wanted, false) else { return [0; 2] };
            let mut wrong = 0;
            MEMORIES.with_borrow_mut(|[right_memory, _]| LINES.with_borrow_mut(|lines| {
                let right = original(&mode, &case, right_memory, i as u32);
                assert_eq!(right.1.why, 0);
                let puts: Vec<_> = right.1.log.iter().filter(|t| t.command < STALL && !t.is_get()).copied().collect();
                for way in 0..3 {
                    let memory = as_bytes(lines);
                    load(memory, &case);
                    if way == 0 {
                        // Nobody moves the read position here: let the ring be free by now.
                        memory[READ_POSITION as usize..][..4].copy_from_slice(&case.write_position.to_be_bytes());
                    }
                    let base = memory.as_mut_ptr();
                    let mut port = Port { logged: Logged::new(memory), ordered: 0 };
                    (port.logged.watch, port.logged.reads, port.logged.value) = case.watch;
                    let user = (&raw mut port).cast();
                    let callbacks = Callbacks {
                        user, transfer: Some(transfer), ordered_put: Some(ordered_put), wait: Some(wait),
                        acknowledge_stall: Some(acknowledge), ring_full: None,
                    };
                    let mut ls = case.ls.clone();
                    // SAFETY: the memory is aligned and as large as said; nothing else uses it.
                    let code = unsafe {
                        match way {
                            0 => shattered_spurs_run_84ab28ab(
                                base, MEMORY as u64, DESCRIPTOR_EA, 256, case.spu_number, std::ptr::null(), rz),
                            1 => shattered_spurs_run_84ab28ab(
                                base, MEMORY as u64, DESCRIPTOR_EA, 256, case.spu_number, &callbacks, rz),
                            _ => shattered_spurs_run_84ab28ab_staged(
                                ls.as_mut_ptr(), case.entry.context, case.entry.descriptor, case.entry.stack, &callbacks, rz),
                        }
                    };
                    let (log, ordered) = (std::mem::take(&mut port.logged.log), port.ordered);
                    let memory = as_bytes(lines);
                    let different = puts.iter().find(|t| {
                        let range = t.address as usize..(t.address + t.size) as usize;
                        if way == 0 && t.command == 0xB0 {
                            // All of the ring line but the read position it knows, set above.
                            let (right, ours) = (&right_memory[range.clone()], &memory[range]);
                            return right[..0xC] != ours[..0xC] || right[0x10..] != ours[0x10..];
                        }
                        right_memory[range.clone()] != memory[range]
                    });
                    let holes = if case.hole.1 > 128 { 2 } else { 1 };
                    if code != 0 || different.is_some() || way > 0 && (log != right.1.log || ordered != holes) {
                        eprintln!("way {way} case {i} {}: result {code}, {different:X?}", case.text);
                        wrong += 1;
                    }
                }
            }));
            [1, wrong]
        });
        println!("C interface, float_rz={rz}: {jobs} jobs x 3 ways, wrong: {wrong}");
        assert_eq!(wrong, 0);
    }
}

#[test]
fn the_c_interface_refuses_nonsense() {
    let mut lines = aligned();
    let base = lines.as_mut_ptr().cast::<u8>();
    let null = std::ptr::null();
    // SAFETY: the memory is as large as said, or the call sees that it cannot be used.
    unsafe {
        assert_eq!(shattered_spurs_run_84ab28ab(std::ptr::null_mut(), 0, 0, 0, 0, null, true), 1);
        assert_eq!(shattered_spurs_run_84ab28ab(base.add(4), 0x1000, 0, 0, 0, null, true), 1);
        assert_eq!(shattered_spurs_run_84ab28ab(base, MEMORY as u64, 0xFFFF_FFF0, 256, 0, null, true), 1);
        assert_eq!(shattered_spurs_run_84ab28ab(base, MEMORY as u64, 0x1000, 256, 0, null, true), 1);
        assert_eq!(shattered_spurs_run_84ab28ab_staged(std::ptr::null_mut(), 0, 0, 0, null, true), 1);
    }
}

/// A pointer that may go to another thread.
#[derive(Clone, Copy)]
struct Shared(*mut u8);
// SAFETY: the tests below only share memory the way the port does.
unsafe impl Send for Shared {}
// SAFETY: as above.
unsafe impl Sync for Shared {}
impl Shared {
    /// The first 8 bytes of the hole.
    fn head(&self, hole: u32) -> &AtomicU64 {
        // SAFETY: inside the memory, aligned, and only used as an atomic meanwhile.
        unsafe { AtomicU64::from_ptr(self.0.add(hole as usize).cast()) }
    }
    fn read(&self, at: u32, size: usize) -> Vec<u8> {
        // SAFETY: inside the memory; called when the job has published it.
        unsafe { std::slice::from_raw_parts(self.0.add(at as usize), size) }.to_vec()
    }
}

/// J13: a reader waits on the jump at the start of the hole, like the RSX. When it
/// sees other bytes, vertices, indices and all commands have to be there.
#[test]
fn a_parked_reader_never_sees_a_part() {
    const PARKED: u64 = 0x2000_0000_DEAD_BEEF; // a jump: the high nibble is 2
    let wanted = Wanted { enough_output: true, reads_until_free: Some(0), read_position: Some(|_, _| 0), write_position: Some(|_| 0), ..Wanted::default() };
    let rounds = cases(3_000);
    let (mut seen, mut seed) = (0, 0);
    let mut lines = aligned();
    let mut expected_memory = memory();
    while seen < rounds {
        seed += 1;
        let Some(case) = job_case(&mut Random::new(seed ^ 13 << 40), &store(), &wanted, false) else { continue };
        let (_, result, log, _) = ours(&case, &mut expected_memory, options(Backend::Scalar, false));
        result.unwrap();
        let memory = as_bytes(&mut lines);
        load(memory, &case);
        // Old bytes everywhere the job will write, so that a missing part shows.
        let puts: Vec<_> = log.iter().filter(|t| matches!(t.command, 0x20 | 0x22)).copied().collect();
        puts.iter().for_each(|t| memory[t.address as usize..][..t.size as usize].fill(0xAA));
        let shared = Shared(memory.as_mut_ptr());
        let hole = case.hole.0;
        shared.head(hole).store(PARKED.to_be(), Ordering::Relaxed);
        std::thread::scope(|scope| {
            let expected = &expected_memory;
            scope.spawn(move || {
                let shared = shared;
                while shared.head(hole).load(Ordering::Acquire) == PARKED.to_be() {
                    std::hint::spin_loop();
                }
                for t in &puts {
                    let range = t.address as usize..(t.address + t.size) as usize;
                    assert_eq!(first_difference(&expected[range], &shared.read(t.address, t.size as usize)), None, "{t:X?}");
                }
            });
            // SAFETY: the memory is as large as said; the reader keeps to the head until it is published.
            let code = unsafe {
                shattered_spurs_run_84ab28ab(shared.0, MEMORY as u64, DESCRIPTOR_EA, 256, case.spu_number, std::ptr::null(), seen % 2 == 0)
            };
            assert_eq!(code, 0);
        });
        seen += 1;
    }
    println!("parked reader: {seen} jobs, never a part");
}

/// J14: six SPU numbers at once give what they give one after the other.
#[test]
fn six_at_once() {
    let wanted = |spu| Wanted {
        enough_output: true, spu_number: Some(spu), reads_until_free: Some(0), read_position: Some(|_, _| 0),
        write_position: Some(|_| 0), ..Wanted::default()
    };
    // Each has memory of its own but the ring table, where their lines are neighbours.
    let rounds = cases(1_000);
    let mut lines: Vec<Vec<Line>> = (0..6).map(|_| aligned()).collect();
    for round in 0..rounds {
        let jobs: Vec<JobCase> = (0..6u32).map(|spu| {
            (0..).find_map(|k| job_case(&mut Random::new(round * 6 + u64::from(spu) + (k << 32)), &store(), &wanted(spu), false)).unwrap()
        }).collect();
        std::thread::scope(|scope| {
            for (case, lines) in jobs.iter().zip(&mut lines) {
                scope.spawn(move || MEMORIES.with_borrow_mut(|[expected, _]| {
                    let (_, result, log, _) = ours(case, expected, options(Backend::Scalar, false));
                    result.unwrap();
                    let memory = as_bytes(lines);
                    load(memory, case);
                    // SAFETY: the memory is this thread's own.
                    let code = unsafe {
                        shattered_spurs_run_84ab28ab(
                            memory.as_mut_ptr(), MEMORY as u64, DESCRIPTOR_EA, 256, case.spu_number, std::ptr::null(), true)
                    };
                    assert_eq!(code, 0);
                    for t in log.iter().filter(|t| t.command < WAIT && t.command != STALL && !t.is_get()) {
                        let range = t.address as usize..(t.address + t.size) as usize;
                        assert_eq!(first_difference(&expected[range.clone()], &memory[range]), None);
                    }
                }));
            }
        });
    }
    println!("six at once: {rounds} rounds");
}
