//! How long the job takes: recompiled C in its truncating mode, scalar Rust, and
//! NEON Rust, on the same meshes. `cargo bench` prints a table.
//!
//! The meshes are made up, after what is known of the game's: strips of 64
//! vertices, of which about 47% of the indices end up skipped (50% of the
//! triangles face away, others are flat or outside). The kernels are timed one by
//! one on the local store that the job gives them. Each NEON one switches the
//! processor's mode there and back, which a job does once. Before anything is
//! timed, all three have to give the same bytes.
// Without the recompiled job or NEON, some of this has nothing to compare.
#![cfg_attr(not(all(have_recompiled, target_arch = "aarch64", feature = "neon")), allow(unused))]
use shattered_spurs as imp;
#[path = "../tests/support/mod.rs"]
mod support;

use imp::job_84ab28ab::{Backend, Frame, Job, Options, Slot, Transfer, run};
use imp::local_store::LocalStore;
use support::generate::*;
use support::oracle::{Mode, call, program};
use support::{Kernel, Logged, Random, Store, slot_words, state_words};

use std::time::Instant;

/// Different meshes of each kind.
const MESHES: u64 = 8;
/// Lifted C, scalar Rust, NEON Rust.
const FORMS: [Option<Backend>; 3] = [None, Some(Backend::Scalar), Some(Backend::Neon)];

/// The mean of the middle half: not moved by interrupts, nor by the clock's steps.
fn middle(mut samples: Vec<u64>) -> f64 {
    samples.sort_unstable();
    let n = samples.len();
    let half = &samples[n / 4..n - n / 4];
    half.iter().sum::<u64>() as f64 / half.len() as f64
}

/// Nanoseconds of each form. `once` prepares, runs one form, and returns its time.
fn measure(rounds: usize, mut once: impl FnMut(Option<Backend>) -> u64) -> [f64; 3] {
    let mut samples = [const { vec![] }; 3];
    for round in 0..rounds + rounds / 8 {
        // One after the other, so that all see the same clock speed.
        for (samples, form) in samples.iter_mut().zip(FORMS) {
            let ns = once(form);
            if round >= rounds / 8 { samples.push(ns) }
        }
    }
    samples.map(middle)
}

fn row(name: &str, [lifted, scalar, neon]: [f64; 3]) {
    let show = |x: f64| if cfg!(have_recompiled) { format!("{x:.1}x") } else { "-".into() };
    println!("| {name} | {lifted:.0} | {scalar:.0} | {neon:.0} | {} | {} |", show(lifted / scalar), show(lifted / neon));
}
fn head(title: &str) {
    println!("\n{title}\n\n| | Lifted C, ns | Scalar Rust, ns | NEON Rust, ns | Scalar speedup | NEON speedup |\n|---|---|---|---|---|---|");
}

fn whole_job(mode: &Mode, case: &JobCase, memory: &mut [u8], ls: &mut Store, form: Option<Backend>, log: &mut Vec<Transfer>) -> (u64, Option<Job>) {
    load(memory, case);
    ls.copy_from_slice(&case.ls[..]);
    let entry = case.entry;
    let Some(backend) = form else {
        let mut ns = 0;
        if cfg!(have_recompiled) {
            let outcome = call(mode, ls, memory, case.watch, 0x38, [entry.context, entry.descriptor, 0, 0, 0, 0], entry.stack, 1, Some(&mut ns));
            assert_eq!(outcome.why, 0);
            *log = outcome.log;
        }
        return (ns, None);
    };
    let mut logged = Logged::new(memory);
    log.clear();
    std::mem::swap(&mut logged.log, log);
    (logged.watch, logged.reads, logged.value) = case.watch;
    let options = Options { backend, float_rz: true, overflow_like_original: false };
    let start = Instant::now();
    let job = run(&mut LocalStore(ls), entry, &mut logged, options);
    let ns = start.elapsed().as_nanos() as u64;
    *log = logged.log;
    (ns, Some(job.expect("the job is sound")))
}

/// The state before each kernel of the first segment, in order.
fn stages(case: &JobCase, job: &Job) -> (Frame, Vec<(Kernel, Store, Slot)>) {
    let frame = job.frame.clone();
    let mut ls = case.ls.clone();
    let mut slot = Slot { visible: 0, used_vertices: 0, used_indices: 0, handedness: 0, skin: 0, ..job.slots[0] };
    put(&mut ls, job.parameters + 0xF0, &[job.mesh]);
    let state = case.entry.stack - 0x100;
    for (at, word) in state_words(job) {
        put(&mut ls, state + at, &[word]);
    }
    let on = |bit: u32| frame.has(bit);
    let order = [
        (Kernel::Process, true), (Kernel::Unpack, true), (Kernel::Skin, on(0x8000)), (Kernel::World, on(0x4000)),
        (Kernel::Clip, true), (Kernel::CullBack, true), (Kernel::WriteXyz, true), (Kernel::Passthrough, true),
        (Kernel::Binormal, on(0x4_0000)),
    ];
    let mut stages = vec![];
    for (kernel, _) in order.into_iter().filter(|(_, on)| *on) {
        put(&mut ls, state + 0x58, &slot_words(&slot));
        stages.push((kernel, ls.clone(), slot));
        if kernel != Kernel::Process {
            kernel.run(Backend::Scalar, &mut LocalStore(&mut ls), &frame, &mut slot);
        }
    }
    (frame, stages)
}

fn main() {
    // `cargo test --benches` only wants to know that it runs.
    let rounds = if std::env::args().any(|a| a == "--bench") { 600 } else { 8 };
    let program = program();
    let mode = Mode::enter(true);
    let mut memory = memory();
    let mut ls = support::store();
    let mut log = Vec::with_capacity(512);
    let kinds = [
        ("Skinned mesh: skin, world, normal, tangent, binormal, one UV set", (0x24_C02C, 0x26, 28), 1),
        ("Skinned mesh", (0x24_C02C, 0x26, 28), 4),
        ("Static mesh: world, normal, one UV set", (0x20_4024, 0x22, 20), 1),
        ("Static mesh", (0x20_4024, 0x22, 20), 4),
    ];
    for (title, features, segments) in kinds {
        let wanted = Wanted {
            segments: Some(segments), size: Some((64, 124)), features: Some(features), cull: Some(3), realistic: Some(50), no_streams: true,
            enough_output: true, reads_until_free: Some(0), read_position: Some(|_, _| 0), write_position: Some(|_| 0),
            hole: Some((HOLES, 0x400)), ..Wanted::default()
        };
        let cases: Vec<_> = (0..MESHES).map(|seed| job_case(&mut Random::new(seed + 1), &program, &wanted, false).expect("it fits")).collect();

        // The same transfers and the same bytes first.
        let mut skipped = 0;
        let mut jobs = vec![];
        for case in &cases {
            let mut all = vec![];
            for form in FORMS.into_iter().filter(|form| form.is_some() || cfg!(have_recompiled)) {
                let (_, job) = whole_job(&mode, case, &mut memory, &mut ls, form, &mut log);
                let written: Vec<u8> = log.iter().filter(|t| t.command < support::STALL && !t.is_get())
                    .flat_map(|t| memory[t.address as usize..][..t.size as usize].to_vec()).collect();
                all.push((written, log.clone()));
                if let Some(job) = job {
                    let store = LocalStore(&mut ls);
                    if form == Some(Backend::Neon) {
                        // Whole segments that are still in the local store: the last of each slot.
                        for slot in job.slots.iter().take(segments as usize) {
                            skipped += (0..slot.visible).filter(|i| store.half(slot.out_indices + 2 * i) == 0xFFFF).count() as u32;
                        }
                        jobs.push(job);
                    }
                }
            }
            assert!(all.windows(2).all(|pair| pair[0] == pair[1]), "the forms differ");
        }
        let looked_at = MESHES as u32 * segments.min(2) * 3 * 124;
        head(&format!(
            "{title}. {segments} × 64 vertices and 124 triangles, {}% of the indices skipped", 100 * skipped / looked_at));

        let mut total = [0.0; 3];
        for case in &cases {
            let times = measure(rounds, |form| whole_job(&mode, case, &mut memory, &mut ls, form, &mut log).0);
            total.iter_mut().zip(times).for_each(|(total, ns)| *total += ns / MESHES as f64);
        }
        row("**Whole job**", total);
        if segments > 1 { continue }

        let stages: Vec<_> = cases.iter().zip(&jobs).map(|(case, job)| stages(case, job)).collect();
        for k in 0..stages[0].1.len() {
            let kernel = stages[0].1[k].0;
            let mut total = [0.0; 3];
            for ((frame, stages), case) in stages.iter().zip(&cases) {
                let (_, before, slot) = &stages[k];
                let state = case.entry.stack - 0x100;
                let times = measure(rounds, |form| {
                    ls.copy_from_slice(&before[..]);
                    let mut slot = *slot;
                    let mut ns = 0;
                    match form {
                        Some(backend) => {
                            let start = Instant::now();
                            kernel.run(backend, &mut LocalStore(&mut ls), frame, &mut slot);
                            ns = start.elapsed().as_nanos() as u64;
                        }
                        None if cfg!(have_recompiled) => {
                            let outcome = call(&mode, &mut ls, &mut [], (!0, 0, 0), kernel.entry(), [state, state + 0x58, 0, 0, 0, 0], state - 0x100, 1, Some(&mut ns));
                            assert_eq!(outcome.why, 0);
                        }
                        None => {}
                    }
                    ns
                });
                total.iter_mut().zip(times).for_each(|(total, ns)| *total += ns / MESHES as f64);
            }
            row(&format!("{kernel:?}"), total);
        }
    }
}
