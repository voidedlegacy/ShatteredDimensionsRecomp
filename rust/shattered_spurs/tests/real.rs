//! The jobs on what the game itself had: every block of its packages, and the jobs in
//! two dumps of its memory. Without a copy of those these tests say so, and pass.
#![cfg_attr(not(have_recompiled), allow(unused))]
mod support;
use shattered_spurs as imp;

use imp::transfer::{Backend, command};
use support::five::package_case;
use support::oracle::{Image, Mode};
use support::real::{Captured, Dump, difference, packages, recorded};
use support::six::{original, ours};
use support::{backends, parallel};

use std::collections::{BTreeMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

/// Scratch in the game's descriptors.
const SCRATCH: u32 = 114_272;

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled jobs")]
fn blocks_of_packages() {
    let blocks = packages();
    if blocks.is_empty() {
        return println!("no packages here: SPURS_PACKAGES_DIR is not set, and run/vfs/cache is empty");
    }
    let mode = Mode::enter(true);
    let step = if cfg!(debug_assertions) { 40 } else { 1 };
    let [ran, wrong, bytes, ended] = parallel(blocks.len() as u64 / step, |i| {
        let (block, size) = &blocks[(i * step) as usize];
        let case = package_case(block, *size, SCRATCH, 0);
        let right = original(&mode, &case, i as u32, None).expect("a block of the game is sound");
        let (result, run) = ours(&case, Backend::Scalar, true);
        let text = result.err().map(|error| format!("{error:?}")).or_else(|| support::six::difference(&case, &right, &run));
        if let Some(text) = &text {
            eprintln!("block {i} of {size} bytes: {text}");
        }
        let sent: u32 = run.log.iter().filter(|t| t.command == command::PUT).map(|t| t.size).sum();
        // The original's result is 0 where a stream ends just there. Nobody reads it.
        [1, (text.is_some() || sent != *size).into(), (*size).into(), (run.result == 0).into()]
    });
    println!("{ran} of {} blocks, {bytes} bytes, wrong: {wrong}; the stream ends in {ended}", blocks.len());
    assert_eq!(wrong, 0);
}

/// Compares one job in both forms: whether they were equal to the original, or why it was
/// refused. `None` if its inputs are not there.
fn compare_job(dump: &mut Dump, mode: &Mode, job: &Captured, rz: bool, results: &mut HashSet<u64>) -> Option<Result<bool, i32>> {
    let name = job.name();
    if let Err(error) = dump.ours(job, Backend::Scalar, rz)? {
        if std::env::var_os("SPURS_SHOW").is_some() {
            let right = dump.original(mode, job).expect("the other found its inputs");
            println!("refused with {error}: {name}, the original ends with {:?}", right.err());
        }
        return Some(Err(error));
    }
    let right = dump.original(mode, job).expect("the other found its inputs");
    let mut texts = vec![];
    for &backend in backends() {
        let run = dump.ours(job, backend, rz).expect("it found its inputs before");
        texts.extend(match (&right, &run) {
            (Ok(right), Ok(run)) => difference(job, right, run),
            (right, run) => Some(format!("ended with {:?}, not {:?}", run.as_ref().err(), right.as_ref().err())),
        });
    }
    for text in &texts {
        eprintln!("{name}, float_rz={rz}: {text}");
    }
    if let Ok(right) = &right {
        let mut hasher = DefaultHasher::new();
        right.written.hash(&mut hasher);
        results.insert(hasher.finish());
    }
    Some(Ok(texts.is_empty()))
}

/// Compares every job of one kind in both dumps, in both modes and forms. Returns how
/// many ran.
fn compare(image: Image) -> u64 {
    let mut total = 0;
    let mut results = HashSet::new();
    for name in ["g", "b"] {
        let Some(mut dump) = Dump::load(name) else {
            println!("no dump {name} here: SPURS_DUMP_DIR is not set, and run/crash1 has none");
            continue;
        };
        let jobs = dump.jobs(image);
        for rz in [false, true] {
            let mode = Mode::enter(rz);
            let (mut equal, mut wrong, mut not_there) = (0, 0, 0);
            let mut refused = BTreeMap::new();
            for job in &jobs {
                match compare_job(&mut dump, &mode, job, rz, &mut results) {
                    None => not_there += 1,
                    // Memory of a job that is over, and that is something else by now.
                    Some(Err(error)) => *refused.entry(error).or_insert(0) += 1,
                    Some(Ok(true)) => equal += 1,
                    Some(Ok(false)) => wrong += 1,
                }
            }
            println!(
                "{image:?}, dump {name}, float_rz={rz}: {} descriptors, {equal} equal in {} forms, {wrong} wrong, {not_there} without \
                 their inputs, refused {refused:?}", jobs.len(), backends().len());
            assert_eq!(wrong, 0);
            total += equal;
        }
    }
    println!("{image:?}: {} different results", results.len());
    total
}

macro_rules! captured {
    ($($name:ident $image:ident;)*) => {$(
        #[test]
        #[cfg_attr(not(have_recompiled), ignore = "needs the recompiled jobs")]
        fn $name() {
            println!("{} runs were equal", compare(Image::$image));
        }
    )*};
}
captured! {
    captured_meshes Mesh;
    captured_commands Commands;
    captured_particles Particles;
    captured_sprites Sprites;
    captured_trails Trail;
    captured_blends Blend;
    captured_clips Clip;
    captured_contacts Contacts;
}

/// Jobs that were recorded while the game played three of its levels.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled jobs")]
fn recorded_jobs() {
    let files = ["doc", "kraven", "scorp"].map(|name| (name, recorded(name)));
    if files.iter().all(|(_, jobs)| jobs.is_empty()) {
        return println!("no recorded jobs here: SPURS_CAPTURE_DIR is not set, and run/spurs_captures has none");
    }
    let mut dump = Dump::empty();
    for (name, jobs) in &files {
        for rz in [false, true] {
            let mode = Mode::enter(rz);
            let mut results: BTreeMap<String, (HashSet<u64>, BTreeMap<_, u64>)> = BTreeMap::new();
            for job in jobs {
                let (different, counts) = results.entry(format!("{:?}", job.image)).or_default();
                let captured = dump.put_in(job);
                *counts.entry(compare_job(&mut dump, &mode, &captured, rz, different)).or_insert(0) += 1;
                dump.take_out(job);
            }
            for (image, (different, counts)) in &results {
                println!("{image} of {name}, float_rz={rz}: {counts:?}, {} different results", different.len());
            }
            let all_are_equal = results.values().all(|(_, counts)| counts.keys().all(|count| *count == Some(Ok(true))));
            assert!(all_are_equal, "{name}: some were wrong or refused");
        }
    }
}
