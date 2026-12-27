//! The test of `six_jobs.rs`, like `faults.rs`: its comparison has to notice every
//! deliberate error in the jobs without a mesh.
#![cfg(have_recompiled)]
#![allow(dead_code, clippy::duplicate_mod)]

include!("support/modules.rs");
mod support;

use fault::Fault;
use support::oracle::{Image, Mode};
use support::contacts::{Kind, contacts_case};
use support::six::{FIVE, LAST, SIX, case, difference, original, ours};
use support::{Random, backends, cases, parallel};
use transfer::{Backend, Error};

use std::sync::atomic::{AtomicU32, Ordering};

/// The errors that a job can have. Those of the ring are in `Fault::ALL`, but the
/// code is shared, so this job has to show them too.
fn faults(image: Image) -> &'static [Fault] {
    use Fault::*;
    match image {
        Image::Mesh => &[],
        Image::Store => &[LostReservationAccepted, StoreAddsToWord, StoreAtLineStart],
        Image::Count => &[
            LostReservationAccepted, CountedBeforeEvent, CounterSaturates, EventOnAnyPort, EventWithFullMailbox, EventNotAcknowledged,
        ],
        Image::Guard => &[
            LostReservationAccepted, GuardBelowZero, GuardNotifiesEarly, GuardAlwaysStoresReady, GuardIgnoresExisting,
            SignalForAnyWorkload, SignalLowWorkloadsOnly,
        ],
        Image::Copy => &[CopyInOnePiece, CopyWithoutBarrier, CopyWholeQuads],
        Image::Program => &[
            ConstantNotSwapped, ConstantOneUse, NoFolding, ConditionKept, FenceKept, TargetOffByOne, PutsWholeProgram,
            ProgramInLocalMemory, ReleasedBeforeSelected, RingReadBelowNew, RingWrapsAtEnd, LabelOldPosition, HoleInOnePut,
            ReadBackUnfenced,
        ],
        Image::Visibility => &[
            ReachWithSign, LastPlaneSkipped, TouchingIsOutside, PartlyInsideCounts, DistanceInsideCounts, DistanceWithoutStep,
            DistanceToCenter, NeonRootOfZero, OccluderKindIgnored, HiddenStaysInList, CountsAllAsVisible, AlwaysTestsAgain,
            NearestOfAllViews, NearestAfterPlanes, KnownOccluderInMask, KnownOccluderIgnored, OccluderNotRemembered,
        ],
        Image::Inflate => &[
            BadHeaderAccepted, DictionaryIgnored, FarDistanceAccepted, IncompleteCodeAccepted,
            StoredSizeUnchecked, NotCutAtWanted, PieceNotAwaited, WholeScratchUsed,
        ],
        Image::Commands => &[
            BlockTakenAtOnce, BufferLimitIgnored, NoBlockMargin, OneJumpInHole, UvOffLikeOthers, AmbientStaysOff,
            ColorsNotLinear, HalfNotRounded, TextureMatrixStays, ControlOfNextSpu, FourthRowEarly, OutputSizeOff,
            PatchedLikePlain, ProgramFlagIgnored, RegistersOffByOne, ShadowSkipped,
        ],
        Image::Particles => &[
            BoundsNotTurned, BoxAxisKept, DragSpaceOfEmitter, EmptyBoundsAreLowest, GravityNotTurned, NoSpeedLimit,
            PicturesStopAtLast, VolumeIgnored, VortexTurnsBack, NeonRawNotNoted, BoxSentFirst, CollisionSkipped,
        ],
        Image::Sprites => &[
            CornersInOrder, DeadSpritesDrawn, NeverFaded, OwnAxesIgnored, WholeSecondAxis,
        ],
        Image::Trail => &[
            AlphaLikeColors, GapsIgnored, ShortDirectionTaken, ArrayAcrossLine, RingReadBelowNew, RingWrapsAtEnd,
            LabelOldPosition, HoleInOnePut, ReadBackUnfenced, DrawNoAlignment,
        ],
        // The code that it shares with 52340253 has to show its errors here, too.
        Image::Draws => &[
            TextureWrapsLikeShadow, SkinWithoutBones, IdColorsTurned, ConstantStaysAfterDraw, OriginAlwaysAdded,
            OwnProgramIgnored, NormalNotScaled, BlockTakenAtOnce, BufferLimitIgnored, NoBlockMargin, OneJumpInHole,
            AmbientStaysOff, ColorsNotLinear, HalfNotRounded, TextureMatrixStays, ControlOfNextSpu, FourthRowEarly,
            OutputSizeOff, PatchedLikePlain, RegistersOffByOne, UvOffLikeOthers,
        ],
        Image::Ribbon => &[
            StepOfThisLength, CurveNotStretched, RevivedCountsTwo, HeadStaysBetween, CaughtUpNotSmooth, VNotWrapped,
            HeadNotHeld, OldMatrixUnknown, LastNodeAges, HeldListMoved,
        ],
        Image::Blend => &[
            SlerpLongWay, SlerpLinear, SlerpUnclamped, OldRangeForgotten, UnsetFloatCopied, LongWayRound,
            ProductTurnedRound, OverlayFloatsSwapped, AbsentJointStays, WeightKept, CombineUsesSecond, RangeNotScanned,
            NoPoseNoBlend,
        ],
        Image::Clip => &[
            SlerpLongWay, SlerpLinear, SlerpUnclamped, OldKeyForgotten, CurveZeroFixed, VectorCutOnce, OldFlagStays,
            ClipEndIgnored, BodyFromNoTurn, UnusedKeySkipped,
        ],
        Image::Contacts => &[
            EdgeFromNormal, ClosedCornerIsOpen, OpenEdgeReachesFar, PierceRootsSwapped, SecondEndByDiameter,
            ClosedEdgeOtherEnd, LowestCornerUsed, OpenEdgeStored, FlatterFace, FewerCutPoints, AllCornersInPatch,
            InverseOtherOrder, ToleranceLarger, OutlineCornersRight, LastOutlineEdgeOutside, LastOutlineEdgeLikeOthers,
            ParallelAtZeroInside, MissedEdgeEndIgnored, CutTieDropped, OpenEdgeTakesTies, FirstRayStays, PatchKeepsCorners,
            SkippedTriangleTested, MaskIgnored, ContactsNotRounded, ContactRingNeverWraps, FullAtWrapIgnored,
        ],
    }
}

/// Cases of 1ED5B24D that show the rarest of its errors: `CutTieDropped`, `OpenEdgeStored`,
/// `LastOutlineEdgeLikeOthers` and `MissedEdgeEndIgnored`, three each. They are run first,
/// so that not all have to be run. If the generator changes, others will show them.
const RARE_CONTACTS: [u64; 12] = [36_222, 41_378, 103_278, 6_599, 7_835, 46_827, 2_497, 8_241, 28_129, 3_079, 3_902, 15_231];

/// Runs cases of one job with each of its errors, in every form that has it, until
/// each was noticed three times. Returns how many errors with their forms there are.
fn check(image: Image, count: u64) -> usize {
    let mode = Mode::enter(true);
    let has_forms = matches!(image, Image::Visibility | Image::Commands | Image::Particles | Image::Sprites | Image::Trail);
    let forms = if has_forms || LAST.contains(&image) { backends() } else { &[Backend::Scalar] };
    let all: Vec<(Fault, Backend, AtomicU32)> = faults(image).iter()
        .flat_map(|&fault| forms.iter().map(move |&backend| (fault, backend, AtomicU32::new(0))))
        .filter(|(fault, backend, _)| !matches!(fault, Fault::NeonRootOfZero | Fault::NeonRawNotNoted) || *backend == Backend::Neon)
        .collect();
    let seen = |times: &AtomicU32| times.load(Ordering::Relaxed);
    let [ran, wrong] = parallel(cases(count).max(count / 5), |i| {
        if all.iter().all(|(_, _, times)| seen(times) >= 3) {
            return [0; 2];
        }
        let known = if image == Image::Contacts { RARE_CONTACTS.get(i as usize) } else { None };
        let i = known.copied().unwrap_or(i);
        let mut random = Random::new(i ^ 79 << 40);
        // Some errors show only where two faces of a hull are equally good,
        // or where a corner is right on an outline.
        let case = match i % 4 {
            0 | 2 if image == Image::Contacts => contacts_case(&mut random, Kind::Hulls),
            1 if image == Image::Contacts => contacts_case(&mut random, Kind::Outline),
            _ => case(&mut random, image),
        };
        let differs = |fault: Option<Fault>, backend, right: &_| {
            let (result, run) = with(fault, || ours(&case, backend, true));
            let text = result.err().map(|error| format!("{error:?}")).or_else(|| difference(&case, right, &run));
            if let (None, Some(text)) = (fault, &text) {
                eprintln!("{backend:?} case {i} {}: {text}", case.text);
            }
            text.is_some()
        };
        if let Err(error) = with(None, || ours(&case, Backend::Scalar, true)).0 {
            // What the library cannot do has to stay refused.
            for (fault, backend, times) in all.iter().filter(|_| error == Error::NotSupported) {
                if with(Some(*fault), || ours(&case, *backend, true)).0 != Err(error) {
                    times.fetch_add(1, Ordering::Relaxed);
                }
            }
            return [0; 2];
        }
        let Ok(right) = original(&mode, &case, i as u32, None) else {
            eprintln!("case {i} {}: the original stopped", case.text);
            return [1, 1];
        };
        for (fault, backend, times) in all.iter().filter(|(_, _, times)| seen(times) < 3) {
            if differs(Some(*fault), *backend, &right) {
                times.fetch_add(1, Ordering::Relaxed);
            }
        }
        [1, forms.iter().filter(|&&backend| differs(None, backend, &right)).count() as u64]
    });
    assert!(ran > 0);
    assert_eq!(wrong, 0, "without an error, all is equal");
    let never: Vec<_> = all.iter().filter(|(_, _, times)| seen(times) == 0).map(|(fault, backend, _)| (fault, backend)).collect();
    println!("{image:?}: {} errors with their forms in {ran} jobs, never noticed: {never:?}", all.len());
    assert!(never.is_empty());
    all.len()
}

/// Checks some jobs, and that `all` of their errors belong to one of them.
fn check_all(images: &[Image], all: &[Fault]) {
    let listed: Vec<Fault> = images.iter().flat_map(|&image| faults(image)).copied().collect();
    let missing: Vec<_> = all.iter().filter(|fault| !listed.contains(fault)).collect();
    assert!(missing.is_empty(), "no job is said to have {missing:?}");
    let total: usize = images.iter().map(|&image| check(image, if image == Image::Contacts { 250_000 } else { 20_000 })).sum();
    println!("{} errors of {images:?}, {total} with their jobs and forms: all noticed", all.len());
}
#[test]
fn every_error_of_the_six_is_noticed() {
    check_all(&SIX, Fault::SIX);
}
#[test]
fn every_error_of_the_five_is_noticed() {
    check_all(&FIVE, Fault::FIVE);
}
#[test]
fn every_error_of_the_last_is_noticed() {
    check_all(&LAST, Fault::LAST);
}
