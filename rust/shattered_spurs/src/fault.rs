//! Deliberate errors, for the test of the tests: each one has to be noticed by a
//! comparison with the recompiled job. In the library they compile to nothing.

macro_rules! faults {
    ($($name:ident,)* ; $($small:ident,)* ; $($five:ident,)* ; $($last:ident,)*) => {
        /// One wrong way to write a part of the job.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[allow(missing_docs, dead_code)] // the names are the description
        pub enum Fault { $($name,)* $($small,)* $($five,)* $($last,)* }
        impl Fault {
            /// All that job 84AB28AB can have: `tests/faults.rs`.
            #[allow(dead_code)]
            pub const ALL: &[Fault] = &[$(Fault::$name,)*];
            /// Those of the other jobs: `tests/six_faults.rs`.
            #[allow(dead_code)]
            pub const SIX: &[Fault] = &[$(Fault::$small,)*];
            /// Those of the next five jobs: `tests/six_faults.rs`, too.
            #[allow(dead_code)]
            pub const FIVE: &[Fault] = &[$(Fault::$five,)*];
            /// And those of the last five.
            #[allow(dead_code)]
            pub const LAST: &[Fault] = &[$(Fault::$last,)*];
        }
    };
}
faults! {
    // Arithmetic
    RoundToNearest, ProductRoundedFirst, NegativeZeroKept, ExtendedRangeIsInfinity,
    ExactReciprocal, ExactReciprocalRoot, RootWithoutStep, RootConstantOne,
    // NEON only
    NeonNoRangeCheck, NeonNoInputCheck, NeonSignedZero, NeonHostRounding,
    // Kernels
    UnpackScale, DeltaSubtracted, MorphRoundedTwice, SkinThreeInfluences, SkinWeightScale, SkinSkipsHalfWeights,
    RowOneLength, RowWithoutFourth, SecondMatrixIgnored,
    ClipKeepsFlagsAtZeroW, ClipNoHighFlag, ClipSwappedPlanes,
    CullCompactsBatches, CullKeepsEnd, CullIgnoresHighFlag, CullOtherEdges, CullIgnoresBase, CullZeroAreaFlipped,
    CullSkipsHiddenWrite, CullCountsVisible, FrustumRestarts, PackScale, PackPositionsAtUsed, BinormalNoHandedness,
    CopyOverPacked, ReplacementUvOnce, UncullCopiesWholeTriangles,
    // Commands
    DrawNoAlignment, DrawSplitLimit,
    // Whole job
    RingReadBelowNew, RingWrapsAtEnd, LabelOldPosition, HoleInOnePut, ReadBackUnfenced, NoWaitBeforePut,
    TailDropped, EmptySegmentKeepsAddress, StreamNotAdvanced, StallNotAcknowledged, LongTransfersSplit,
    // Guest memory
    PublishedHeadFirst,
;
    // 8BA47F48, 1744C81F, 659A236B: words that others change too
    LostReservationAccepted,
    StoreAddsToWord, StoreAtLineStart,
    CountedBeforeEvent, CounterSaturates, EventOnAnyPort, EventWithFullMailbox, EventNotAcknowledged,
    GuardBelowZero, GuardNotifiesEarly, GuardAlwaysStoresReady, GuardIgnoresExisting, SignalForAnyWorkload,
    SignalLowWorkloadsOnly,
    // 491C48D0
    CopyInOnePiece, CopyWithoutBarrier, CopyWholeQuads,
    // F65B77DD
    ConstantNotSwapped, ConstantOneUse, NoFolding, ConditionKept, FenceKept, TargetOffByOne, PutsWholeProgram,
    ProgramInLocalMemory, ReleasedBeforeSelected,
    // 2FED1CAA
    ReachWithSign, LastPlaneSkipped, TouchingIsOutside, PartlyInsideCounts, DistanceInsideCounts, DistanceWithoutStep,
    DistanceToCenter, NeonRootOfZero, OccluderKindIgnored, HiddenStaysInList, CountsAllAsVisible, AlwaysTestsAgain,
    NearestOfAllViews, NearestAfterPlanes, KnownOccluderInMask, KnownOccluderIgnored, OccluderNotRemembered,
;
    // 106D6DD6
    BadHeaderAccepted, DictionaryIgnored, FarDistanceAccepted, IncompleteCodeAccepted,
    StoredSizeUnchecked, NotCutAtWanted, PieceNotAwaited, WholeScratchUsed,
    // 52340253
    BlockTakenAtOnce, BufferLimitIgnored, NoBlockMargin, OneJumpInHole, UvOffLikeOthers, AmbientStaysOff,
    ColorsNotLinear, HalfNotRounded, TextureMatrixStays, ControlOfNextSpu, FourthRowEarly, OutputSizeOff,
    PatchedLikePlain, ProgramFlagIgnored, RegistersOffByOne, ShadowSkipped,
    // 16900ED7
    BoundsNotTurned, BoxAxisKept, DragSpaceOfEmitter, EmptyBoundsAreLowest, GravityNotTurned, NoSpeedLimit,
    PicturesStopAtLast, VolumeIgnored, VortexTurnsBack, NeonRawNotNoted, BoxSentFirst, CollisionSkipped,
    // 989F9A66
    CornersInOrder, DeadSpritesDrawn, NeverFaded, OwnAxesIgnored, WholeSecondAxis,
    // 9811847F
    AlphaLikeColors, GapsIgnored, ShortDirectionTaken, ArrayAcrossLine,
;
    // FD5B897D
    TextureWrapsLikeShadow, SkinWithoutBones, IdColorsTurned, ConstantStaysAfterDraw, OriginAlwaysAdded,
    OwnProgramIgnored, NormalNotScaled,
    // 4928F3BB
    StepOfThisLength, CurveNotStretched, RevivedCountsTwo, HeadStaysBetween, CaughtUpNotSmooth, VNotWrapped,
    HeadNotHeld, OldMatrixUnknown, LastNodeAges, HeldListMoved,
    // 1ED5B24D: triangle, sphere and capsule
    EdgeFromNormal, ClosedCornerIsOpen, OpenEdgeReachesFar, PierceRootsSwapped, SecondEndByDiameter, ClosedEdgeOtherEnd,
    // box
    LowestCornerUsed, OpenEdgeStored, FlatterFace, FewerCutPoints, AllCornersInPatch,
    // hull
    InverseOtherOrder, ToleranceLarger, OutlineCornersRight, LastOutlineEdgeOutside, LastOutlineEdgeLikeOthers,
    ParallelAtZeroInside, MissedEdgeEndIgnored, CutTieDropped, OpenEdgeTakesTies, FirstRayStays, PatchKeepsCorners,
    // and the job
    SkippedTriangleTested, MaskIgnored, ContactsNotRounded, ContactRingNeverWraps, FullAtWrapIgnored,
    // BE9F0B01 and 9FDE3AD8: joints
    SlerpLongWay, SlerpLinear, SlerpUnclamped,
    // BE9F0B01
    OldRangeForgotten, UnsetFloatCopied, LongWayRound, ProductTurnedRound, OverlayFloatsSwapped, AbsentJointStays,
    WeightKept, CombineUsesSecond, RangeNotScanned, NoPoseNoBlend,
    // 9FDE3AD8
    OldKeyForgotten, CurveZeroFixed, VectorCutOnce, OldFlagStays, ClipEndIgnored, BodyFromNoTurn, UnusedKeySkipped,
}

/// Whether this error is switched on.
#[inline(always)]
pub(crate) fn on(fault: Fault) -> bool {
    crate::injected(fault)
}
