//! The jobs without a mesh against the recompiled ones: transfers in order,
//! all of guest memory, the result, and the local store.
#![cfg_attr(not(all(have_recompiled, target_arch = "aarch64", feature = "neon")), allow(unused))]
mod support;
use shattered_spurs as imp;

use imp::transfer::{Backend, Error};
use support::contacts::{Kind, contacts_case};
use support::oracle::{Image, Mode};
use support::six::{Case, FIVE, case, difference, original, ours};
use support::{Random, backends, cases, parallel};

/// Compares `count` cases. Returns how many ran, were wrong, and were refused.
fn compare(name: &str, rz: bool, count: u64, make: impl Fn(&mut Random, u64) -> Case + Sync) -> [u64; 3] {
    let mode = Mode::enter(rz);
    let totals = parallel(count, |i| {
        let case = make(&mut Random::new(i ^ 31 << 40), i);
        let first = ours(&case, Backend::Scalar, rz);
        if let Err(error) = first.0 {
            // The original would stop too, or run wild. If it may, it is not run.
            assert!(error.is_clean() && first.1.log.is_empty() && first.1.memory == case.memory, "case {i} {}: {error:?}", case.text);
            if error == Error::Halts {
                assert!(original(&mode, &case, i as u32, None).is_err(), "case {i} {}: the original did not stop", case.text);
            }
            if std::env::var_os("SPURS_SHOW").is_some() {
                println!("refused {error:?}: case {i} {}", case.text);
            }
            return [0, 0, 1];
        }
        let right = original(&mode, &case, i as u32, None).unwrap_or_else(|why| panic!("case {i} {}: stopped, {why}", case.text));
        let mut wrong = 0;
        for &backend in backends() {
            let (result, run) = ours(&case, backend, rz);
            let text = result.err().map(|error| format!("{error:?}")).or_else(|| difference(&case, &right, &run));
            if let Some(text) = text {
                eprintln!("{backend:?} case {i} {}: {text}", case.text);
                wrong += 1;
            }
        }
        [1, wrong, 0]
    });
    println!("{name}, float_rz={rz}: [ran, wrong, refused] {totals:?}");
    assert_eq!(totals[1], 0);
    totals
}

macro_rules! jobs {
    ($($name:ident $image:ident $count:literal, $rare:literal;)*) => {$(
        #[test]
        #[cfg_attr(not(have_recompiled), ignore = "needs the recompiled jobs")]
        fn $name() {
            for rz in [false, true] {
                let [ran, _, refused] = compare(stringify!($name), rz, cases($count), |random, _| case(random, Image::$image));
                assert!(ran > $rare * refused, "too many were refused");
            }
        }
    )*};
}
// How many cases, and how many run for each one that is refused, at least. Of inflating,
// a tenth is streams that are cut off: the original stops there, too. Of draws, a tenth has
// inputs that are wrong, or a result that is too large.
jobs! {
    store_word Store 20_000, 20;
    count_job Count 20_000, 20;
    guard_notify Guard 20_000, 20;
    copy_memory Copy 10_000, 20;
    patch_program Program 10_000, 20;
    visibility Visibility 40_000, 20;
    inflate Inflate 12_000, 5;
    commands Commands 12_000, 10;
    particles Particles 20_000, 20;
    sprites Sprites 20_000, 20;
    trail Trail 20_000, 20;
    draws Draws 12_000, 5;
    move_ribbons Ribbon 40_000, 20;
    blend_poses Blend 40_000, 20;
    play_clips Clip 40_000, 20;
}

/// Runs without the recompiled jobs: the scalar form has to give the same as the
/// NEON one, and neither may depend on the mode or change it.
#[test]
fn both_forms_are_equal() {
    let [ran, wrong] = parallel(cases(150_000), |i| {
        // One in three is a small job of the five.
        let image = if i % 3 == 0 { FIVE[1 + i as usize / 3 % 4] } else { Image::Visibility };
        let case = case(&mut Random::new(i ^ 32 << 40), image);
        let (result, first) = ours(&case, Backend::Scalar, false);
        let mut wrong = 0;
        for (backend, rz) in backends().iter().flat_map(|&backend| [(backend, false), (backend, true)]) {
            let (other, run) = ours(&case, backend, rz);
            let text = if other != result { Some(format!("{other:?}, not {result:?}")) } else { difference(&case, &first, &run) };
            if let Some(text) = text {
                eprintln!("{backend:?}, float_rz={rz} case {i} {}: {text}", case.text);
                wrong += 1;
            }
        }
        [1, wrong]
    });
    println!("{} forms in both modes: {ran} jobs, wrong: {wrong}", backends().len());
    assert_eq!(wrong, 0);
}

/// Every kind of shape and triangle. A tenth is hulls against edges that are parallel to
/// one of theirs, and most of those are cases that the original has to do.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled jobs")]
fn contacts() {
    for rz in [false, true] {
        let [ran, _, refused] = compare("contacts", rz, cases(60_000), |random, _| case(random, Image::Contacts));
        assert!(ran > 20 * refused, "too many were refused");
    }
}
/// The hulls alone: where two directions are equally good, the order of the faces decides,
/// and some of that shows once in tens of thousands of jobs.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled jobs")]
fn hulls() {
    for rz in [false, true] {
        let [ran, _, refused] = compare("hulls", rz, cases(110_000), |random, i| {
            contacts_case(random, [Kind::Hulls, Kind::Hulls, Kind::GridHull, Kind::Outline][i as usize % 4])
        });
        assert!(ran > 20 * refused, "too many were refused");
    }
}
/// Places of the original that the game was never seen to reach. Most of these jobs are
/// refused, and the others have to be right.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled jobs")]
fn rare_contacts() {
    for rz in [false, true] {
        for kind in [Kind::Shuffled, Kind::EndAtCorner, Kind::OnOutline] {
            let [ran, _, refused] = compare(&format!("{kind:?}"), rz, cases(20_000), |random, _| contacts_case(random, kind));
            assert!(ran > 0 && refused > 0);
        }
    }
}
