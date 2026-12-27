//! The C interface of all jobs: `shattered_spurs_try_run`, and one function for each.
mod support;
use shattered_spurs as imp;

use imp::ffi::{self, Callbacks, HostCallbacks, JOBS, Job, shattered_spurs_try_run};
use imp::host::{Host, Line, Mailboxes};
use imp::local_store::{LocalStore, SIZE};
use imp::transfer::{Backend, Error, Transfer, Transfers};
use support::oracle::{Image, Mode};
use support::five::{PARTICLE_SYSTEM, commands_difference, particles_case};
use support::contacts::{Kind, SHAPES, contacts_case};
use support::six::{Case, DESCRIPTOR_EA, FIVE, LAST, Run, SIX, Six, case, contacts_difference, forget_stack, original, ours, put_words, word};
use support::{Logged, Random, backends, cases, first_difference, parallel, store};

use std::ffi::c_void;
use std::ptr::null;

/// Memory that is aligned like the port's.
struct Aligned(Vec<Line>);
impl Aligned {
    fn new(bytes: &[u8]) -> Self {
        let mut lines = Self(vec![Line([0; 128]); bytes.len().div_ceil(128)]);
        lines.bytes()[..bytes.len()].copy_from_slice(bytes);
        lines
    }
    fn bytes(&mut self) -> &mut [u8] {
        // SAFETY: a line is 128 bytes without padding.
        unsafe { std::slice::from_raw_parts_mut(self.0.as_mut_ptr().cast(), 128 * self.0.len()) }
    }
}

/// The port of the test: what `Six` does, and the reservation.
struct Port<'a> {
    six: Six<'a>,
    reserved: Line,
    ordered: u32,
}
/// # Safety
/// `user` is the test's port, and nothing else uses it.
unsafe fn port<'a>(user: *mut c_void) -> &'a mut Port<'a> {
    // SAFETY: by the condition above.
    unsafe { &mut *user.cast() }
}
// SAFETY of all below: the library calls them with the test's port, and with pointers
// that are valid during the call.
unsafe extern "C" fn transfer(user: *mut c_void, ls: *mut u8, t: *const Transfer) -> i32 {
    let (ls, t) = unsafe { (&mut *ls.cast::<[u8; SIZE]>(), *t) };
    unsafe { port(user) }.six.transfer(&mut LocalStore(ls), t).map_or(-1, |()| 0)
}
unsafe extern "C" fn ordered_put(user: *mut c_void, ls: *mut u8, t: *const Transfer) -> i32 {
    unsafe { port(user) }.ordered += 1;
    unsafe { transfer(user, ls, t) }
}
unsafe extern "C" fn wait(user: *mut c_void, tags: u32) {
    unsafe { port(user) }.six.wait(tags)
}
unsafe extern "C" fn get_line(user: *mut c_void, ea: u32, line: *mut u8) -> i32 {
    let port = unsafe { port(user) };
    let Ok(loaded) = port.six.get_line(ea) else { return -1 };
    port.reserved = loaded;
    unsafe { *line.cast() = loaded.0 };
    0
}
unsafe extern "C" fn put_line(user: *mut c_void, ea: u32, line: *const u8) -> i32 {
    let port = unsafe { port(user) };
    let after = Line(unsafe { *line.cast() });
    port.six.put_line(ea, &port.reserved, &after).map_or(-1, |stored| i32::from(!stored))
}
unsafe extern "C" fn in_mbox_count(user: *mut c_void) -> u32 {
    unsafe { port(user) }.six.waiting()
}
unsafe extern "C" fn out_mbox(user: *mut c_void, value: u32) {
    unsafe { port(user) }.six.send(value)
}
unsafe extern "C" fn out_intr_mbox(user: *mut c_void, value: u32) {
    unsafe { port(user) }.six.interrupt(value)
}
unsafe extern "C" fn in_mbox(user: *mut c_void) -> u32 {
    unsafe { port(user) }.six.receive()
}

fn host(user: *mut c_void) -> HostCallbacks {
    HostCallbacks {
        dma: Callbacks {
            user, transfer: Some(transfer), ordered_put: Some(ordered_put), wait: Some(wait), acknowledge_stall: None, ring_full: None,
        },
        get_line: Some(get_line), put_line_conditional: Some(put_line), in_mbox_count: Some(in_mbox_count), out_mbox: Some(out_mbox),
        out_intr_mbox: Some(out_intr_mbox), in_mbox: Some(in_mbox),
    }
}
fn job(case: &Case, memory: &mut Aligned, rz: bool) -> Job {
    let bytes = memory.bytes();
    Job {
        vm_base: bytes.as_mut_ptr(), vm_size: bytes.len() as u64, job_ea: DESCRIPTOR_EA, job_size: 256, spu_number: case.spu_number,
        spurs_ea: case.spurs, float_rz: rz,
    }
}
fn by_name(image: Image) -> unsafe extern "C" fn(*const Job, *const HostCallbacks) -> i32 {
    match image {
        Image::Mesh => ffi::shattered_spurs_run_mesh,
        Image::Store => ffi::shattered_spurs_run_8ba47f48,
        Image::Count => ffi::shattered_spurs_run_1744c81f,
        Image::Guard => ffi::shattered_spurs_run_659a236b,
        Image::Copy => ffi::shattered_spurs_run_491c48d0,
        Image::Program => ffi::shattered_spurs_run_f65b77dd,
        Image::Visibility => ffi::shattered_spurs_run_2fed1caa,
        Image::Inflate => ffi::shattered_spurs_run_106d6dd6,
        Image::Commands => ffi::shattered_spurs_run_52340253,
        Image::Particles => ffi::shattered_spurs_run_16900ed7,
        Image::Sprites => ffi::shattered_spurs_run_989f9a66,
        Image::Trail => ffi::shattered_spurs_run_9811847f,
        Image::Draws => ffi::shattered_spurs_run_fd5b897d,
        Image::Ribbon => ffi::shattered_spurs_run_4928f3bb,
        Image::Blend => ffi::shattered_spurs_run_be9f0b01,
        Image::Clip => ffi::shattered_spurs_run_9fde3ad8,
        Image::Contacts => ffi::shattered_spurs_run_1ed5b24d,
    }
}

/// How the library gets at guest memory.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// By its hash, with all of the port's functions.
    Called,
    /// By its own function, with those too.
    ByName,
    /// By its hash, without any.
    Direct,
}

/// Changes a case to one that needs nobody else: neither other threads, nor an RSX
/// that reads on, nor mailboxes. So the ring is free, and the port is none.
fn alone(case: &mut Case) {
    case.others = Default::default();
    if let Some(line) = case.ring_line() {
        let [write, position] = [8, 0x10].map(|at| word(&case.memory, line + at));
        put_words(&mut case.memory, position, &[write]);
    }
    if case.image == Image::Count {
        case.memory[DESCRIPTOR_EA as usize + 0x3F] |= 0x40;
    }
    if case.image == Image::Contacts {
        let line = word(&case.memory, word(&case.memory, DESCRIPTOR_EA + 0x34) + 4) + 32 * case.spu_number;
        put_words(&mut case.memory, line + 0x10, &[0x5_0000]);
    }
}

/// What differs between the original and what the library makes of a case.
fn wrong(mode: &Mode, case: &Case, expected: Result<u32, Error>, right: &Result<Run, i32>, way: Way) -> Option<String> {
    let mut case_memory = Aligned::new(&case.memory);
    let job = job(case, &mut case_memory, mode.rz);
    let (mut result, handled, log, ordered);
    if way == Way::Direct {
        result = -1;
        // SAFETY: the memory is aligned, as large as said, and this thread's own.
        handled = unsafe { shattered_spurs_try_run(case.image.hash(), &job, null(), &mut result) } == 1;
        (log, ordered) = (None, 0);
    } else {
        // SAFETY: as above. The library does not keep a reference while it calls.
        let memory = unsafe { std::slice::from_raw_parts_mut(job.vm_base, job.vm_size as usize) };
        let mut port = Port { six: Six { logged: Logged::new(memory), others: case.others }, reserved: Line([0; 128]), ordered: 0 };
        let logged = &mut port.six.logged;
        (logged.watch, logged.reads, logged.value) = case.others.watch;
        let host = host((&raw mut port).cast());
        // SAFETY: as above, and the callbacks are for this port.
        (result, handled) = unsafe {
            if way == Way::ByName {
                let result = by_name(case.image)(&job, &host);
                (result, result == 0)
            } else {
                let mut result = -1;
                let handled = shattered_spurs_try_run(case.image.hash(), &job, &host, &mut result);
                (result, handled == 1)
            }
        };
        (log, ordered) = (Some(std::mem::take(&mut port.six.logged.log)), port.ordered);
    }
    let after = case_memory.bytes();
    if handled != (result == 0) {
        return Some(format!("handled {handled}, but the result is {result}"));
    }
    if way == Way::Direct && matches!(case.image, Image::Commands | Image::Draws) {
        // There are no mailboxes, so nobody could give it memory.
        let is_right = result == Error::NeedsHost as i32 || expected.is_err() && result != 0;
        return (!is_right || case.memory != after[..case.memory.len()]).then(|| format!("not refused, but {result}"));
    }
    if let (true, Err(expected)) = (FIVE.contains(&case.image) || LAST.contains(&case.image), expected) {
        if result != expected as i32 {
            return Some(format!("refused with {result}, not with {expected:?}"));
        }
    }
    if !handled {
        // Refused: right if the original stops, or has too small a buffer.
        let sound = right.is_ok() && !case.output_too_small && result != Error::BadMesh as i32;
        return (sound || case.memory != after[..case.memory.len()] || log.is_some_and(|log| !log.is_empty())).then(|| format!("refused with {result}"));
    }
    let Ok(right) = right else { return Some("the original stopped".into()) };
    if let Some(mut log) = log {
        if matches!(case.image, Image::Store | Image::Count | Image::Guard) {
            log.iter_mut().for_each(|t| t.local = 0);
        }
        forget_stack(case.image, &mut log);
        if log != right.log {
            return Some("other transfers".into());
        }
        // The RSX, or for contacts the PPU, may be waiting for something of these.
        if (ordered > 0) != matches!(case.image, Image::Program | Image::Trail | Image::Commands | Image::Draws | Image::Contacts) {
            return Some(format!("{ordered} ordered stores"));
        }
    }
    let size = right.memory.len();
    let after = &mut after[..size];
    if case.image == Image::Contacts {
        return contacts_difference(right, after);
    }
    if matches!(case.image, Image::Commands | Image::Draws) {
        return commands_difference(case, right, &Run { memory: after.to_vec(), ls: store(), log: vec![], result: 0 });
    }
    if let (Way::Direct, Some(line)) = (way, case.ring_line()) {
        let known = line as usize + 0xC;
        after[known..known + 4].copy_from_slice(&right.memory[known..known + 4]);
    }
    first_difference(&right.memory, after)
}

fn through_the_c_interface(images: &[Image]) {
    for rz in [false, true] {
        let mode = Mode::enter(rz);
        for &image in images {
            let is_large = matches!(image, Image::Program | Image::Inflate | Image::Commands | Image::Draws);
            let count = cases(if is_large { 1_500 } else { 5_000 });
            let [jobs, bad] = parallel(count, |i| {
                let mut case = case(&mut Random::new(i ^ 57 << 40), image);
                let mut bad = 0;
                for ways in [&[Way::Called, Way::ByName][..], &[Way::Direct]] {
                    if ways[0] == Way::Direct {
                        alone(&mut case);
                    }
                    // On what is refused the original would run forever, or run wild.
                    let expected = ours(&case, Backend::Scalar, rz).0;
                    let is_unsound = matches!(expected, Err(error) if error != Error::Halts);
                    let right = if is_unsound { Err(-1) } else { original(&mode, &case, i as u32, None) };
                    for &way in ways {
                        if let Some(text) = wrong(&mode, &case, expected, &right, way) {
                            eprintln!("{image:?} {way:?} case {i} {}: {text}", case.text);
                            bad += 1;
                        }
                    }
                }
                [1, bad]
            });
            println!("{image:?}, float_rz={rz}: {jobs} jobs x 3 ways, wrong: {bad}");
            assert_eq!(bad, 0);
        }
    }
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled jobs")]
fn six_jobs_through_the_c_interface() {
    through_the_c_interface(&SIX);
}
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled jobs")]
fn five_jobs_through_the_c_interface() {
    through_the_c_interface(&FIVE);
}
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled jobs")]
fn last_jobs_through_the_c_interface() {
    through_the_c_interface(&LAST);
}

/// Runs a job by its hash. Returns what `try_run` does, and the result.
fn try_run(hash: u64, job: *const Job, host: *const HostCallbacks) -> (i32, i32) {
    let mut result = -1;
    // SAFETY: the callers below give valid jobs, or such that the call sees they are not.
    let handled = unsafe { shattered_spurs_try_run(hash, job, host, &mut result) };
    (handled, result)
}

#[test]
fn what_cannot_run_is_refused_without_a_trace() {
    assert_eq!(JOBS.len(), 17);
    assert!(Image::HASHES.iter().all(|hash| JOBS.contains(hash)));
    let mut random = Random::new(5);
    for image in SIX.into_iter().chain(FIVE).chain(LAST) {
        let mut case = case(&mut random, image);
        if image == Image::Count {
            put_words(&mut case.memory, DESCRIPTOR_EA + 0x34, &[0x8000]);
            case.memory[DESCRIPTOR_EA as usize + 0x3F] = 5;
        }
        if image == Image::Guard {
            put_words(&mut case.memory, DESCRIPTOR_EA + 0x34, &[0x8000]);
        }
        let mut memory = Aligned::new(&case.memory);
        let before = memory.bytes().to_vec();
        let good = job(&case, &mut memory, true);
        let hash = image.hash();
        let refused = |error: Error| (0, error as i32);

        assert_eq!(try_run(hash ^ 1, &good, null()), refused(Error::UnknownJob));
        assert_eq!(try_run(0, null(), null()), refused(Error::UnknownJob));
        assert_eq!(try_run(hash, null(), null()), refused(Error::BadDescriptor));
        let bad = [
            Job { vm_base: std::ptr::null_mut(), ..good }, Job { vm_base: good.vm_base.wrapping_add(4), ..good }, Job { vm_size: 0x4010, ..good },
            Job { job_ea: 0xFFFF_FFF0, ..good }, Job { job_ea: 0, ..good }, Job { job_ea: 0x100, ..good },
        ];
        for bad in &bad {
            assert_eq!(try_run(hash, bad, null()), refused(Error::BadDescriptor), "{image:?}");
        }
        // Half of a pair of functions.
        let none = Callbacks { user: std::ptr::null_mut(), transfer: None, ordered_put: None, wait: None, acknowledge_stall: None, ring_full: None };
        let empty = HostCallbacks {
            dma: none, get_line: None, put_line_conditional: None, in_mbox_count: None, out_mbox: None, out_intr_mbox: None, in_mbox: None,
        };
        assert_eq!(try_run(hash, &good, &HostCallbacks { get_line: Some(get_line), ..empty }), refused(Error::NeedsHost));
        assert_eq!(try_run(hash, &good, &HostCallbacks { out_mbox: Some(out_mbox), ..empty }), refused(Error::NeedsHost));
        if image == Image::Count {
            assert_eq!(try_run(hash, &good, &empty), refused(Error::NeedsHost), "no mailboxes");
        }
        if matches!(image, Image::Commands | Image::Draws) {
            assert_eq!(try_run(hash, &good, &empty), refused(Error::NeedsHost), "no mailboxes");
            assert_eq!(try_run(hash, &good, null()), refused(Error::NeedsHost), "no mailboxes");
        }
        if image == Image::Guard {
            assert_eq!(try_run(hash, &Job { spurs_ea: 0, ..good }, &empty), refused(Error::NeedsHost));
        }
        // SAFETY: a missing result is allowed.
        assert_eq!(unsafe { shattered_spurs_try_run(1, &good, null(), std::ptr::null_mut()) }, 0);
        assert!(memory.bytes() == before, "{image:?} left a trace");
    }
}

/// Runs a case that nothing here can do in every way there is. Returns how many did not
/// refuse it with `NotSupported`, or changed something, or asked the port for anything.
fn left_a_trace(case: &Case) -> u64 {
    let mut wrong = 0;
    for rz in [false, true] {
        for &backend in backends() {
            let (result, run) = ours(case, backend, rz);
            wrong += u64::from(result != Err(Error::NotSupported) || !run.log.is_empty() || run.memory != case.memory);
        }
        let mut memory = Aligned::new(&case.memory);
        let before = memory.bytes().to_vec();
        let job = job(case, &mut memory, rz);
        // SAFETY: the memory is this function's, and the library keeps no reference while it calls.
        let shared = unsafe { std::slice::from_raw_parts_mut(job.vm_base, job.vm_size as usize) };
        let mut port = Port { six: Six { logged: Logged::new(shared), others: case.others }, reserved: Line([0; 128]), ordered: 0 };
        let host = host((&raw mut port).cast());
        let mut refusals = vec![try_run(case.image.hash(), &job, &host)];
        // SAFETY: the job is the test's own, and valid.
        refusals.push((0, unsafe { by_name(case.image)(&job, &host) }));
        // Inputs come through the port. Nothing else may.
        let is_input = |t: &Transfer| t.is_get() || t.command >= support::STALL;
        wrong += u64::from(port.ordered > 0 || !port.six.logged.log.iter().all(is_input));
        refusals.push(try_run(case.image.hash(), &job, null()));
        // SAFETY: as above.
        refusals.push((0, unsafe { by_name(case.image)(&job, null()) }));
        wrong += refusals.iter().filter(|&&refusal| refusal != (0, Error::NotSupported as i32)).count() as u64;
        wrong += u64::from(memory.bytes() != before);
    }
    wrong
}

/// Shapes that job 1ED5B24D leaves to the recompiled one: where that has a normal that
/// nobody set, where the game was never seen to go, and what is no sound body.
#[test]
fn contacts_that_are_refused_leave_no_trace() {
    use Kind::*;
    const HULL: u32 = SHAPES + 0x50;
    const HULL_DATA: u32 = HULL + 0x48;
    let half = |case: &Case, at: u32| word(&case.memory, at) >> 16;
    let put_half = |case: &mut Case, at: u32, half: u32| case.memory[at as usize..][..2].copy_from_slice(&(half as u16).to_be_bytes());
    let faces = |case: &Case| HULL_DATA + 24 * half(case, HULL);
    let edges = |case: &Case| faces(case) + 20 * half(case, HULL + 2);
    let any_face = |case: &Case, random: &mut Random| faces(case) + 20 * random.below(half(case, HULL + 2));
    let any_edge = |case: &Case, random: &mut Random| edges(case) + 20 * random.below(half(case, HULL + 4));
    type Change<'a> = &'a (dyn Fn(&mut Case, &mut Random) + Sync);
    // What it is, which jobs, whether all of them are, and what is changed in them.
    let list: [(&str, Kind, bool, Change); 12] = [
        ("a normal that nobody set", Parallel, false, &|_, _| {}),
        ("0x60C8", EndAtCorner, false, &|_, _| {}),
        ("0xE310", OnOutline, false, &|_, _| {}),
        ("0xE420, or no normal", Shuffled, false, &|_, _| {}),
        ("another kind of shape", Mixed, true, &|case, random| put_words(&mut case.memory, SHAPES, &[4 + random.below(!4)])),
        ("a hull before another shape", Hulls, true, &|case, _| put_half(case, word(&case.memory, DESCRIPTOR_EA + 0x34), 2)),
        ("0xDDE8, a face without edges", Hulls, true, &|case, random| { let face = any_face(case, random); put_half(case, face + 16, 0) }),
        ("no faces", Hulls, true, &|case, _| put_half(case, HULL + 2, 0)),
        ("edges behind the last", Hulls, true, &|case, random| { let face = any_face(case, random); put_half(case, face + 18, 0xFFFF) }),
        ("a neighbor that is not there", Hulls, true, &|case, random| { let edge = any_edge(case, random); put_half(case, edge + 18, 0xFFFF) }),
        ("a vertex that is not there", Hulls, true, &|case, random| { let edge = any_edge(case, random); put_half(case, edge + 16, 0xFFFF) }),
        ("a first face that is not there", Hulls, true, &|case, random| put_half(case, HULL + 8 + 2 * random.below(6), 0x7FFF)),
    ];
    for (i, (name, kind, is_always, change)) in list.into_iter().enumerate() {
        let [refused, wrong] = parallel(cases(3_000), |k| {
            let mut random = Random::new(k ^ (90 + i as u64) << 40);
            let mut case = contacts_case(&mut random, kind);
            change(&mut case, &mut random);
            if !is_always && ours(&case, Backend::Scalar, true).0 != Err(Error::NotSupported) {
                return [0, 0];
            }
            [1, left_a_trace(&case)]
        });
        println!("{name}: {refused} refused, wrong: {wrong}");
        assert!(refused > 0 && wrong == 0, "{name}");
    }
}

/// Particles that collide with something: nothing here can do it, so that the
/// recompiled job has to find everything as it was.
#[test]
fn collisions_are_refused_without_a_trace() {
    let [_, wrong] = parallel(cases(2_000), |i| {
        let mut random = Random::new(i ^ 83 << 40);
        let mut case = particles_case(&mut random, None);
        let user = 0x30 + 8 * (word(&case.memory, DESCRIPTOR_EA + 8) as u16 as u32 / 8 + 1);
        let slot = word(&case.memory, DESCRIPTOR_EA + user + 4);
        let j = random.below(4);
        let (mask, module) = (PARTICLE_SYSTEM + 0x4C, PARTICLE_SYSTEM + 0x54 + 108 * j);
        let [on, emitters] = [mask, module + 4].map(|at| word(&case.memory, at));
        if i % 8 == 0 {
            // The system says that there is a second cache buffer.
            put_words(&mut case.memory, PARTICLE_SYSTEM + 0x50, &[1 + random.below(4)]);
        } else {
            put_words(&mut case.memory, mask, &[on | 1 << j]);
            put_words(&mut case.memory, module, &[6, emitters | 1 << slot]);
        }
        [1, left_a_trace(&case)]
    });
    assert_eq!(wrong, 0);
}

/// A callback that refuses ends the job. The library says that it was started, so
/// that nobody runs the recompiled one after it.
#[test]
fn a_refused_transfer_is_not_a_clean_refusal() {
    unsafe extern "C" fn refuse(_: *mut c_void, _: *mut u8, _: *const Transfer) -> i32 { 1 }
    for seed in 0..50 {
        let case = case(&mut Random::new(seed), Image::Copy);
        if word(&case.memory, DESCRIPTOR_EA + 0x44) == 0 {
            continue;
        }
        let mut memory = Aligned::new(&case.memory);
        let good = job(&case, &mut memory, false);
        let mut host = host(std::ptr::null_mut());
        host.dma.transfer = Some(refuse);
        assert_eq!(try_run(Image::Copy.hash(), &good, &host), (1, Error::TransferRefused as i32));
    }
}
