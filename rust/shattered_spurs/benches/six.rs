//! How long the jobs without a mesh take: recompiled C in its truncating mode, scalar
//! Rust, and NEON Rust where there is one. `cargo bench --bench six` prints a table, and
//! `cargo bench --bench six -- 52340253` only the rows with that in their names.
//!
//! The jobs are made up, in sizes that the game was seen to use. With a copy of the
//! game's packages and dumps there are two more tables: inflating its blocks, and
//! its own jobs. All three forms run on a local store that is set up, with the same
//! transfers in main memory, whose time is included. Before anything is timed, they
//! have to give the same bytes.
#![cfg_attr(not(all(have_recompiled, target_arch = "aarch64", feature = "neon")), allow(unused))]
use shattered_spurs as imp;
#[path = "../tests/support/mod.rs"]
mod support;

use imp::guest::Guest;
use imp::host::{Descriptor, Line};
use imp::job_106d6dd6::run_directly;
use imp::job_491c48d0::copy_directly;
use imp::transfer::Backend;
use support::five::{commands_case_like, package_case, particles_case, sprites_case, trail_case};
use support::contacts::{Kind, contacts_case};
use support::last::{blend_case, clip_case, draws_case_like, ribbon_case};
use support::oracle::{Image, Mode};
use support::real::{Dump, difference as real_difference, packages};
use support::six::{Case, DESCRIPTOR_EA, Scene, copy_case, difference, original, ours, program_case, run_staged, visibility_case};
use support::{Random, backends};

use std::time::Instant;

/// Different jobs of each kind.
const JOBS: u64 = 8;

/// The mean of the middle half: not moved by interrupts, nor by the clock's steps.
fn middle(mut samples: Vec<u64>) -> f64 {
    samples.sort_unstable();
    let n = samples.len();
    let half = &samples[n / 4..n - n / 4];
    half.iter().sum::<u64>() as f64 / half.len() as f64
}

/// One run of a form, in nanoseconds. `None` is the recompiled job.
fn time(mode: &Mode, case: &Case, form: Option<Backend>) -> u64 {
    let mut ns = 0;
    let Some(backend) = form else {
        original(mode, case, 1, Some(&mut ns)).expect("the job is sound");
        return ns;
    };
    let (mut ls, staged) = case.stage();
    let mut memory = case.memory.clone();
    let mut log = Vec::with_capacity(support::LOG_LIMIT);
    let start = Instant::now();
    let result = run_staged(case, staged.entry, backend, true, &mut ls, &mut memory, &mut log);
    ns = start.elapsed().as_nanos() as u64;
    result.expect("the job is sound");
    ns
}

/// The copy as the C interface does it without callbacks.
fn time_directly(case: &Case, lines: &mut [Line]) -> u64 {
    let descriptor = Descriptor(case.memory[DESCRIPTOR_EA as usize..][..128].try_into().unwrap());
    // SAFETY: aligned, and nobody else uses it.
    let guest = unsafe { Guest::new(lines.as_mut_ptr().cast(), 128 * lines.len() as u64) };
    guest.write(0, &case.memory).expect("it is large enough");
    let start = Instant::now();
    copy_directly(&descriptor, &guest).expect("the job is sound");
    start.elapsed().as_nanos() as u64
}

/// Whether the user wants to see this.
fn is_wanted(name: &str) -> bool {
    let mut words = std::env::args().skip(1).filter(|word| !word.starts_with('-')).peekable();
    words.peek().is_none() || words.any(|word| name.contains(&word))
}

fn row(mode: &Mode, name: &str, rounds: usize, make: impl Fn(&mut Random) -> Case) {
    if !is_wanted(name) {
        return;
    }
    let cases: Vec<_> = (0..JOBS).map(|seed| make(&mut Random::new(seed + 1))).collect();
    let image = cases[0].image;
    let backends = if matches!(image, Image::Copy | Image::Program | Image::Inflate) { &[Backend::Scalar] } else { backends() };
    if cfg!(have_recompiled) {
        for case in &cases {
            let right = original(mode, case, 1, None).expect("the job is sound");
            for &backend in backends {
                assert_eq!(difference(case, &right, &ours(case, backend, true).1), None, "the forms differ");
            }
        }
    }
    // Lifted C, scalar, NEON, without callbacks.
    let mut total = [0.0; 4];
    let mut lines = vec![Line([0; 128]); cases.iter().map(|case| case.memory.len()).max().unwrap().div_ceil(128)];
    for case in &cases {
        let mut samples = [const { vec![] }; 4];
        for round in 0..rounds + rounds / 8 {
            // One after the other, so that all see the same clock speed.
            let mut once = [
                if cfg!(have_recompiled) { time(mode, case, None) } else { 0 }, time(mode, case, Some(Backend::Scalar)), 0, 0,
            ];
            if backends.len() > 1 { once[2] = time(mode, case, Some(Backend::Neon)) }
            if image == Image::Copy { once[3] = time_directly(case, &mut lines) }
            if round >= rounds / 8 { samples.iter_mut().zip(once).for_each(|(samples, ns)| samples.push(ns)) }
        }
        total.iter_mut().zip(samples).for_each(|(total, samples)| *total += middle(samples) / JOBS as f64);
    }
    let show = |ns: f64| if ns > 0.0 { format!("{ns:.0}") } else { "-".into() };
    let times = |ns: f64| if ns > 0.0 && total[0] > 0.0 { format!("{:.1}x", total[0] / ns) } else { "-".into() };
    println!(
        "| {name} | {} | {} | {} | {} | {} | {} | {} |", show(total[0]), show(total[1]), show(total[2]), show(total[3]), times(total[1]),
        times(total[2]), times(total[3]));
}

/// Inflates blocks of the game's packages: MB of output for each second.
fn package_rows(mode: &Mode, rounds: usize) {
    const BLOCKS: usize = 200;
    let blocks = packages();
    if blocks.is_empty() || !is_wanted("106D6DD6") {
        return;
    }
    let cases: Vec<_> = blocks.iter().step_by(blocks.len().div_ceil(BLOCKS)).map(|(block, size)| (package_case(block, *size, 114_272, 0), *size)).collect();
    let mut lines = vec![Line([0; 128]); cases.iter().map(|(case, _)| case.memory.len()).max().unwrap().div_ceil(128)];
    let mut total = [0.0; 3];
    for (case, _) in &cases {
        if cfg!(have_recompiled) {
            let right = original(mode, case, 1, None).expect("the block is sound");
            assert_eq!(difference(case, &right, &ours(case, Backend::Scalar, true).1), None, "the forms differ");
        }
        let descriptor = Descriptor(case.memory[DESCRIPTOR_EA as usize..][..128].try_into().unwrap());
        // SAFETY: aligned, and nobody else uses it.
        let guest = unsafe { Guest::new(lines.as_mut_ptr().cast(), 128 * lines.len() as u64) };
        guest.write(0, &case.memory).expect("it is large enough");
        let mut samples = [const { vec![] }; 3];
        for _ in 0..rounds.div_ceil(20) {
            let start = Instant::now();
            run_directly(&descriptor, &guest).expect("the block is sound");
            samples[2].push(start.elapsed().as_nanos() as u64);
            samples[0].push(if cfg!(have_recompiled) { time(mode, case, None) } else { 0 });
            samples[1].push(time(mode, case, Some(Backend::Scalar)));
        }
        total.iter_mut().zip(samples).for_each(|(total, samples)| *total += middle(samples));
    }
    let bytes: u32 = cases.iter().map(|(_, size)| size).sum();
    let [lifted, staged, direct] = total.map(|ns| if ns > 0.0 { 1000.0 * f64::from(bytes) / ns } else { f64::NAN });
    println!("\n106D6DD6 on {} of {} blocks of the game's packages, {bytes} bytes of output\n", cases.len(), blocks.len());
    println!("| Lifted C, MB/s | Rust with transfers, MB/s | Rust directly, MB/s | Speedup | Direct speedup |\n|---|---|---|---|---|");
    println!("| {lifted:.0} | {staged:.0} | {direct:.0} | {:.1}x | {:.1}x |", staged / lifted, direct / lifted);
}

/// Runs the captured jobs of the game that are still whole.
fn captured_rows(mode: &Mode, rounds: usize) {
    let mut head = true;
    for (image, title) in [
        (Image::Mesh, "84AB28AB"), (Image::Commands, "52340253"), (Image::Particles, "16900ED7"), (Image::Sprites, "989F9A66"),
        (Image::Trail, "9811847F"), (Image::Draws, "FD5B897D"), (Image::Blend, "BE9F0B01"), (Image::Contacts, "1ED5B24D"),
    ] {
        if !cfg!(have_recompiled) || !is_wanted(title) {
            continue;
        }
        let (mut total, mut count) = ([0.0; 3], 0);
        for name in ["g", "b"] {
            let Some(mut dump) = Dump::load(name) else { return };
            for job in dump.jobs(image) {
                let Some(Ok(_)) = dump.ours(&job, Backend::Scalar, true) else { continue };
                let mut samples = [const { vec![] }; 3];
                for _ in 0..rounds.div_ceil(20) {
                    let right = dump.original(mode, &job).expect("its inputs are there").expect("it is sound");
                    samples[0].push(right.ns);
                    for (samples, &backend) in samples[1..].iter_mut().zip(backends()) {
                        let run = dump.ours(&job, backend, true).expect("its inputs are there");
                        let run = run.expect("it is sound");
                        assert_eq!(real_difference(&job, &right, &run), None, "the forms differ");
                        samples.push(run.ns);
                    }
                }
                count += 1;
                total.iter_mut().zip(samples).for_each(|(total, samples)| *total += if samples.is_empty() { 0.0 } else { middle(samples) });
            }
        }
        if count == 0 {
            continue;
        }
        if std::mem::take(&mut head) {
            println!("\nJobs of the game, from two dumps: the mean of all that are still whole\n");
            println!("| Job | Jobs | Lifted C, ns | Scalar Rust, ns | NEON Rust, ns | Scalar speedup | NEON speedup |\n|---|---|---|---|---|---|---|");
        }
        let [lifted, scalar, neon] = total.map(|ns| ns / f64::from(count));
        println!("| {title} | {count} | {lifted:.0} | {scalar:.0} | {neon:.0} | {:.1}x | {:.1}x |", lifted / scalar, lifted / neon);
    }
}

fn main() {
    // `cargo test --benches` only wants to know that it runs.
    let rounds = if std::env::args().any(|a| a == "--bench") { 400 } else { 8 };
    let mode = Mode::enter(true);
    println!(
        "| Job | Lifted C, ns | Scalar Rust, ns | NEON Rust, ns | Copied directly, ns | Scalar speedup | NEON speedup | Direct speedup |");
    println!("|---|---|---|---|---|---|---|---|");
    let scenes = [
        ("2FED1CAA kind 0: 114 boxes, 1 view, 2 occluders", Scene { kind: 0, bodies: 114, views: 1, occluders: 2 }),
        ("2FED1CAA kind 0: 8 boxes, 1 view, no occluder", Scene { kind: 0, bodies: 8, views: 1, occluders: 0 }),
        ("2FED1CAA kind 2: 64 boxes, 2 views, 2 occluders", Scene { kind: 2, bodies: 64, views: 2, occluders: 2 }),
        ("2FED1CAA kind 3: 64 spheres, 2 views, 2 occluders", Scene { kind: 3, bodies: 64, views: 2, occluders: 2 }),
    ];
    for (name, scene) in scenes {
        row(&mode, name, rounds, |random| visibility_case(random, Some(scene)));
    }
    // Each clones 3 MB of ring, so there are fewer rounds.
    row(&mode, "F65B77DD: 208 bytes, 5 constants", rounds / 4, |random| program_case(random, true));
    for (name, size, a, b) in [
        ("491C48D0: 256 bytes, same alignment", 256, 0, 0), ("491C48D0: 16 KB, same alignment", 0x4000, 0, 0),
        ("491C48D0: 64 KB, same alignment", 0x1_0000, 16, 16), ("491C48D0: 64 KB, different alignment", 0x1_0000, 3, 8),
    ] {
        row(&mode, name, rounds, |random| copy_case(random, Some((size, a, b))));
    }
    for (name, count, has_state) in [
        ("52340253: 1 draw", 1, false), ("52340253: 8 draws", 8, false), ("52340253: 8 draws with a state of their own", 8, true),
        ("52340253: 40 draws", 40, false),
    ] {
        row(&mode, name, rounds / 4, |random| commands_case_like(random, count, Some(has_state)));
    }
    for (name, kind, count) in [
        ("16900ED7: 32 particles, force", 1, 32), ("16900ED7: 170 particles, drag", 3, 170), ("16900ED7: 170 particles, vortex", 5, 170),
    ] {
        row(&mode, name, rounds, |random| particles_case(random, Some((kind, count))));
    }
    for (name, count, along) in [
        ("989F9A66: 32 sprites", 32, false), ("989F9A66: 170 sprites", 170, false), ("989F9A66: 170 sprites along their velocity", 170, true),
    ] {
        row(&mode, name, rounds, |random| sprites_case(random, Some((count, along))));
    }
    for (name, nodes, width) in [("9811847F: 32 nodes, turned to the eye", 32, 1), ("9811847F: 32 nodes of 4 points", 32, 4)] {
        row(&mode, name, rounds, |random| trail_case(random, Some((nodes, width))));
    }
    for (name, count) in [("FD5B897D: 1 draw", 1), ("FD5B897D: 8 draws", 8)] {
        row(&mode, name, rounds / 4, |random| draws_case_like(random, count, true));
    }
    for (name, nodes, across) in [("4928F3BB: 32 nodes of 1 point", 32, 1), ("4928F3BB: 32 nodes of 4 points", 32, 4)] {
        row(&mode, name, rounds, |random| ribbon_case(random, Some((nodes, across))));
    }
    for (name, joints) in [("BE9F0B01: 32 joints", 32), ("BE9F0B01: 120 joints", 120)] {
        row(&mode, name, rounds, |random| blend_case(random, Some(joints)));
    }
    for (name, tracks) in [("9FDE3AD8: 32 tracks", 32), ("9FDE3AD8: 120 tracks", 120)] {
        row(&mode, name, rounds, |random| clip_case(random, Some(tracks)));
    }
    for (name, kind) in [
        ("1ED5B24D: a sphere, 1 triangle", Kind::Spheres), ("1ED5B24D: a capsule, 1 triangle", Kind::Capsules),
        ("1ED5B24D: a box, 1 triangle", Kind::Boxes), ("1ED5B24D: a hull, 1 triangle", Kind::Hulls),
    ] {
        row(&mode, name, rounds, |random| contacts_case(random, kind));
    }
    package_rows(&mode, rounds);
    captured_rows(&mode, rounds);
}
