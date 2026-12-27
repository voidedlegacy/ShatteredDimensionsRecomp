//! Job 2FED1CAA52E7242F: which bodies each view can see, and how far away they
//! are.
//!
//! Inputs: a header, the bodies, and room for the results. The views are in the
//! cache buffer. Word 0 of the header is the kind of job:
//!
//! | Kind | Bodies | Result |
//! |---|---|---|
//! | 0, 1 | Boxes in one view | The numbers of those that it sees |
//! | 2 | Boxes in up to 16 views | For each view a list of number and distance |
//! | 3 | Spheres in up to 16 views | The same |
//!
//! A view has planes around it, and occluders, which are sets of planes behind
//! something large. A body inside of one is hidden. As the same occluder tends to
//! hide a body again, each body remembers its last one for the next view, or the
//! next time.

use crate::fault::{Fault, on};
use crate::local_store::{LocalStore, SIZE, a16};
use crate::math::{ThroughF64, gt};
use crate::transfer::{Backend, Entry, Error, Transfer, Transfers, command, fits, inputs};
use crate::visibility::{Body, OneByOne, Planes, Tests};

/// The largest transfer that the original accepts.
const MOST: u32 = 0x4000;
/// Bytes of a view, and of an occluder in it.
const VIEW: u32 = 256;
const OCCLUDER: u32 = 88;
/// Planes that there is room for in each of them.
const VIEW_PLANES: u32 = 12;
const OCCLUDER_PLANES: u32 = 5;
/// Bytes of a box for the kinds 0 and 1.
const PLAIN_BOX: u32 = 28;
/// Farther away than everything.
const FAR: u32 = 0x7DB4_8E51;
/// Instead of the number of an occluder.
const NO_OCCLUDER: u8 = 0xFF;

/// Bits of [`View::flags`].
const ALL_OCCLUDERS: u32 = 1;
const KEEP_NEAREST: u32 = 1;

/// Where everything is in the local store.
#[derive(Clone, Copy, Debug)]
struct Layout {
    header: u32,
    bodies: Range,
    results: Range,
    views: u32,
    output: Range,
}
#[derive(Clone, Copy, Debug)]
struct Range {
    at: u32,
    size: u32,
}
impl Range {
    /// `at`, if `size` bytes from there on are inside. The original would write
    /// over something else.
    fn place(&self, at: u32, size: u32) -> Result<u32, Error> {
        let inside = at >= self.at && u64::from(at) + u64::from(size) <= u64::from(self.at) + u64::from(self.size);
        if inside { Ok(at) } else { Err(Error::BadMesh) }
    }
    fn count(&self, ls: &mut LocalStore, at: u32) -> Result<(), Error> {
        let at = self.place(at, 4)?;
        ls.set_word(at, ls.word(at).wrapping_add(1));
        Ok(())
    }
}

/// Runs the job that is set up in `ls`.
///
/// `float_rz` says whether the thread truncates during the job, as in
/// [`crate::transfer::Options`]. The results do not depend on it.
pub fn run<T: Transfers>(ls: &mut LocalStore, entry: Entry, t: &mut T, backend: Backend, float_rz: bool) -> Result<(), Error> {
    let Entry { context, descriptor, .. } = entry;
    let (inputs, count) = inputs::<3>(ls, entry)?;
    if count < 2 {
        return Err(Error::MissingInput);
    }
    let [(header, header_size), bodies, results] = inputs;
    let [bodies, results] = [bodies, results].map(|(at, size)| Range { at, size: a16(size) });
    let output = Range { at: ls.word(context + 0x1C), size: ls.word(descriptor + 0x18) };
    let layout = Layout { header, bodies, results, views: ls.word(context + 4), output };
    let tag = ls.word(context + 0x24);
    if header_size < 8 || bodies.at % 16 != 0 || results.at % 16 != 0 || layout.views % 16 != 0 {
        return Err(Error::BadMesh);
    }
    if layout.views == 0 {
        return Err(Error::MissingInput);
    }
    if tag > 31 {
        return Err(Error::Halts);
    }

    // What goes where. The original looks at this only when it is done.
    let results_need = |size: u32| if count < 3 || size > results.size { Err(Error::MissingInput) } else { Ok(size) };
    let mut puts = [None; 2];
    let kind = ls.word(header);
    match kind {
        0 | 1 => {
            fits(output.at, output.size)?;
            let occluders = u32::from(ls.byte(layout.views + 0xE5));
            puts = if occluders == 0 {
                [Some((output.at, 0x48, output.size)), None]
            } else {
                [Some((results.at, 0x50, results_need(a16(4 * occluders))?)), Some((output.at, 0x58, output.size))]
            };
        }
        2 | 3 => {
            if header_size < 0x14 || count < 3 {
                return Err(Error::MissingInput);
            }
            let all = u64::from(stride(ls, header, kind == 3)) * u64::from(ls.word(header + 4));
            if all > bodies.size.into() {
                return Err(Error::BadMesh);
            }
            puts = [
                Some((results.at, 0x50, results_need(a16(ls.word(results.at)))?)),
                Some((bodies.at, 0x58, a16(all as u32))),
            ];
        }
        _ => {}
    }
    for (local, at, size) in puts.iter().flatten() {
        if (local | ls.word(descriptor + at + 4) | size) % 16 != 0 || *size > MOST {
            return Err(Error::Halts);
        }
    }

    test(ls, &layout, kind, backend, float_rz)?;
    for (local, at, size) in puts.into_iter().flatten() {
        let address = ls.word(descriptor + at + 4);
        t.transfer(ls, Transfer { command: command::PUT, local, address, size, tag })?;
    }
    Ok(())
}

/// Bytes from one body to the next: its numbers, and a few bytes for occluders.
fn stride(ls: &LocalStore, header: u32, sphere: bool) -> u32 {
    ls.word(header + 0xC).saturating_add(if sphere { 0x24 } else { 0x2C })
}

/// Everything between the inputs and the transfers.
fn test(ls: &mut LocalStore, layout: &Layout, kind: u32, backend: Backend, float_rz: bool) -> Result<(), Error> {
    let _ = float_rz;
    #[cfg(all(target_arch = "aarch64", feature = "neon"))]
    if backend == Backend::Neon {
        use crate::simd_aarch64::{job_mode, scope};
        let _mode = job_mode(float_rz);
        // Nothing in `test_with` uses Rust's own floating point, but for the
        // scalar form, which this is not.
        return scope(|a| test_with(&mut crate::visibility::FourAtOnce(a), ls, layout, kind));
    }
    #[cfg(all(target_arch = "aarch64", feature = "neon"))]
    let _mode = crate::simd_aarch64::job_mode(false);
    let _ = backend;
    test_scalar(ls, layout, kind)
}

/// Kept in one piece, so that it runs in the mode set by [`test`].
#[inline(never)]
fn test_scalar(ls: &mut LocalStore, layout: &Layout, kind: u32) -> Result<(), Error> {
    test_with(&mut OneByOne::<ThroughF64>::new(), ls, layout, kind)
}

#[inline(always)]
fn test_with<X: Tests>(tests: &mut X, ls: &mut LocalStore, layout: &Layout, kind: u32) -> Result<(), Error> {
    match kind {
        0 => list_visible(tests, ls, layout, 8),
        1 => list_visible(tests, ls, layout, 4),
        2 => all_views::<X, false>(tests, ls, layout),
        3 => all_views::<X, true>(tests, ls, layout),
        _ => Ok(()),
    }
}

/// The planes of an occluder at `at`, if it is one of the wanted `kinds`.
#[inline(always)]
fn occluder(ls: &LocalStore, at: u32, flags: u32, kinds: u8) -> Result<Option<Planes>, Error> {
    let applies = flags & ALL_OCCLUDERS != 0 || ls.byte(at + 85) & kinds != 0;
    if !applies && !on(Fault::OccluderKindIgnored) {
        return Ok(None);
    }
    let planes = Planes { at: at + 4, count: ls.word(at) };
    if planes.count > OCCLUDER_PLANES { Err(Error::BadMesh) } else { Ok(Some(planes)) }
}

/// The first occluders of a job, each prepared when it is needed first.
struct Prepared<X: Tests>([Option<X::Set>; 16]);
impl<X: Tests> Prepared<X> {
    fn new() -> Self {
        Self([const { None }; 16])
    }
    /// Whether the body is inside of the occluder with this number in the job.
    #[inline(always)]
    fn inside<const SPHERE: bool>(&mut self, tests: &mut X, ls: &LocalStore, i: u32, planes: Planes, body: &X::Body) -> bool {
        match self.0.get_mut(i as usize) {
            Some(set) => {
                let set = set.get_or_insert_with(|| tests.set(ls, planes));
                tests.inside::<SPHERE>(ls, set, body)
            }
            None => {
                let set = tests.set(ls, planes);
                tests.inside::<SPHERE>(ls, &set, body)
            }
        }
    }
}

fn frustum(ls: &LocalStore, view: u32) -> Result<Planes, Error> {
    let planes = Planes { at: view, count: ls.word(view + 0xC0) };
    if planes.count > VIEW_PLANES { Err(Error::BadMesh) } else { Ok(planes) }
}

/// Three words in a row.
fn three(ls: &LocalStore, at: u32) -> [u32; 3] {
    [0, 4, 8].map(|k| ls.word(at + k))
}

/// Kinds 0 and 1: tests boxes against one view. The output has their count, the
/// count of the visible ones, and the numbers of those.
#[inline(always)]
fn list_visible<X: Tests>(tests: &mut X, ls: &mut LocalStore, layout: &Layout, kinds: u8) -> Result<(), Error> {
    let Layout { header, bodies, results, views: view, output } = *layout;
    let planes = frustum(ls, view)?;
    let occluders = u32::from(ls.byte(view + 0xE5));
    let first = view.wrapping_add(ls.word(view + 0xE8));
    let flags = ls.word(view + 0xF0);
    if first % 4 != 0 {
        return Err(Error::BadMesh);
    }
    let (planes, mut prepared) = (tests.set(ls, planes), Prepared::new());
    let (mut inside, mut visible) = (0, 0);
    'boxes: for i in 0..ls.word(header + 4) {
        let at = bodies.place(bodies.at + PLAIN_BOX.wrapping_mul(i), PLAIN_BOX)?;
        let body = tests.body(Body { center: three(ls, at), extent: three(ls, at + 12) });
        if tests.outside::<false>(ls, &planes, &body) {
            continue;
        }
        inside += 1;
        for k in 0..occluders {
            let Some(planes) = occluder(ls, first.wrapping_add(OCCLUDER * k), flags, kinds)? else { continue };
            if prepared.inside::<false>(tests, ls, k, planes, &body) {
                results.count(ls, results.at + 4 * k)?;
                if on(Fault::HiddenStaysInList) { break }
                continue 'boxes;
            }
        }
        let place = output.place(output.at + 8 + 4 * visible, 4)?;
        ls.set_word(place, ls.word(at + 24));
        visible += 1;
    }
    let place = output.place(output.at, 8)?;
    ls.set_word(place, inside);
    ls.set_word(place + 4, if on(Fault::CountsAllAsVisible) { inside } else { visible });
    Ok(())
}

/// What a view needs for every body.
#[derive(Clone, Copy, Debug)]
struct View {
    planes: Planes,
    eye: [u32; 3],
    scale: u32,
    mask: u32,
    /// How many occluders of the view before are also in this one. The table says
    /// under which number.
    known: u8,
    table: u32,
    occluders: u32,
    first_occluder: u32,
    /// How many occluders the views before have together.
    occluders_before: u32,
    /// Where a body keeps the occluder of the view before, and of this one.
    slot_before: u32,
    slot: u32,
    flags: u32,
    /// Its part of the results: +4 where its list is, +8 how long, +0xC where the
    /// counts of its occluders are, +0x10 how many bodies were tested in full. The
    /// first two are relative to +4.
    results: u32,
}

impl View {
    fn read(ls: &LocalStore, layout: &Layout, i: u32, occluders_before: u32) -> Result<Self, Error> {
        let at = layout.views + VIEW * i;
        let first_occluder = at.wrapping_add(ls.word(at + 0xE8));
        let view = Self {
            planes: frustum(ls, at)?,
            eye: three(ls, at + 0xC4),
            scale: ls.word(at + 0xDC),
            mask: ls.word(at + 0xE0),
            known: ls.byte(at + 0xE4),
            table: at.wrapping_add(ls.word(at + 0xEC)),
            occluders: u32::from(ls.byte(at + 0xE5)),
            first_occluder,
            occluders_before,
            slot_before: u32::from(ls.byte(at + 0xE6)),
            slot: u32::from(ls.byte(at + 0xE7)),
            flags: ls.word(at + 0xF0),
            results: layout.results.place(layout.results.at + 16 * i, 0x14)?,
        };
        if first_occluder % 4 != 0 { Err(Error::BadMesh) } else { Ok(view) }
    }
    fn occluder(&self, ls: &LocalStore, i: u32) -> Result<Option<Planes>, Error> {
        occluder(ls, self.first_occluder.wrapping_add(OCCLUDER * i), self.flags, 2)
    }
    /// The number of an occluder in the whole job. A table can name one that the
    /// view does not have: that is none of the next view's.
    fn number(&self, i: u32) -> u32 {
        if i < self.occluders { self.occluders_before + i } else { u32::MAX }
    }
}

/// How a view sees a body.
enum Seen {
    /// It is outside of the view.
    No,
    /// It is hidden. The mask may get a bit for that.
    Hidden(bool),
    Yes,
}

/// The original has no limit. Its masks have 16 bits for the views.
const VIEWS: usize = 16;

/// Kinds 2 and 3: tests bodies against several views.
#[inline(always)]
fn all_views<X: Tests, const SPHERE: bool>(tests: &mut X, ls: &mut LocalStore, layout: &Layout) -> Result<(), Error> {
    let Layout { header, bodies, results, .. } = *layout;
    let [count, view_count] = [4, 8].map(|at| ls.word(header + at));
    let phase = ls.word(header + 0x10) & 7;
    let stride = stride(ls, header, SPHERE);
    if stride % 4 != 0 || view_count as usize > VIEWS || layout.views + VIEW * view_count > SIZE as u32 {
        return Err(Error::BadMesh);
    }
    let mut views = [const { None }; VIEWS];
    let mut occluders = 0;
    for (i, place) in views.iter_mut().enumerate().take(view_count as usize) {
        let view = View::read(ls, layout, i as u32, occluders)?;
        occluders += view.occluders;
        *place = Some((view, tests.set(ls, view.planes)));
    }
    let mut prepared = Prepared::new();

    for i in 0..count {
        let at = bodies.at + stride * i; // inside: `run` checked it
        let number = ls.word(at);
        if number == 0 {
            continue;
        }
        let mask = ls.word(at + 4);
        ls.set_word(at + 8, 0);
        let extent = if SPHERE { [ls.word(at + 0x20), 0, 0] } else { three(ls, at + 0x20) };
        let body = tests.body(Body { center: three(ls, at + 0x14), extent });
        let slots = Range { at: at + if SPHERE { 0x24 } else { 0x2C }, size: ls.word(header + 0xC) };
        let test_again = i & 7 == phase || on(Fault::AlwaysTestsAgain);

        let (mut nearest_visible, mut nearest, mut seen) = (FAR, FAR, 0u32);
        for (v, (view, planes)) in views.iter().flatten().enumerate() {
            if mask & view.mask == 0 {
                continue;
            }
            let distance = tests.distance::<SPHERE>(&body, view.eye, view.scale);
            let keep = view.flags & KEEP_NEAREST != 0 || on(Fault::NearestOfAllViews);
            if on(Fault::NearestAfterPlanes) && tests.outside::<SPHERE>(ls, planes, &body) {
                continue;
            }
            if gt(nearest, distance) && keep {
                nearest = distance;
            }
            match look::<X, SPHERE>(tests, ls, (view, planes, &mut prepared), &body, slots, results, test_again)? {
                Seen::No => {}
                Seen::Hidden(false) if !on(Fault::KnownOccluderInMask) => {}
                Seen::Hidden(_) => seen |= 0x1_0000 << v,
                Seen::Yes => {
                    seen |= 1 << v;
                    let length = ls.word(view.results + 8);
                    ls.set_word(view.results + 8, length.wrapping_add(1));
                    let list = (view.results + 4).wrapping_add(ls.word(view.results + 4));
                    let place = results.place(list.wrapping_add(length.wrapping_mul(8)), 8)?;
                    if place % 4 != 0 {
                        return Err(Error::BadMesh);
                    }
                    ls.set_word(place, number);
                    ls.set_word(place + 4, distance);
                    if gt(nearest_visible, distance) && keep {
                        nearest_visible = distance;
                    }
                }
            }
        }
        ls.set_word(at + 0xC, nearest_visible);
        ls.set_word(at + 0x10, nearest);
        ls.set_word(at + 8, ls.word(at + 8) | seen);
    }
    Ok(())
}

/// Tests a body against the planes and the occluders of one view.
#[inline(always)]
fn look<X: Tests, const SPHERE: bool>(
    tests: &mut X, ls: &mut LocalStore, (view, planes, prepared): (&View, &X::Set, &mut Prepared<X>), body: &X::Body, slots: Range,
    results: Range, test_again: bool,
) -> Result<Seen, Error> {
    if tests.outside::<SPHERE>(ls, planes, body) {
        return Ok(Seen::No);
    }
    let slot = |ls: &mut LocalStore, occluder: u8| -> Result<(), Error> {
        let at = slots.place(slots.at + view.slot, 1)?;
        ls.0[at as usize] = occluder;
        Ok(())
    };
    let hides = |ls: &mut LocalStore, occluder: u32| {
        let counts = (view.results + 4).wrapping_add(ls.word(view.results + 0xC));
        let at = counts.wrapping_add(4 * occluder);
        if at % 4 != 0 { Err(Error::BadMesh) } else { results.count(ls, at) }
    };

    let before = ls.byte(slots.at + view.slot_before);
    if view.known > before {
        // The occluder of the view before comes first, if this view has it too.
        let number = ls.byte(view.table.wrapping_add(before.into()));
        if number != NO_OCCLUDER && !on(Fault::KnownOccluderIgnored) {
            if let Some(planes) = view.occluder(ls, number.into())? {
                if prepared.inside::<SPHERE>(tests, ls, view.number(number.into()), planes, body) {
                    hides(ls, number.into())?;
                    results.count(ls, view.results + 0x10)?;
                    slot(ls, number)?;
                    return Ok(Seen::Hidden(SPHERE));
                }
            }
        }
        slot(ls, NO_OCCLUDER)?;
    } else if !test_again {
        return Ok(Seen::Yes); // nothing hid it before: tested every eighth time
    }

    results.count(ls, view.results + 0x10)?;
    for i in 0..view.occluders {
        if let Some(planes) = view.occluder(ls, i)? {
            if prepared.inside::<SPHERE>(tests, ls, view.number(i), planes, body) {
                hides(ls, i)?;
                if !on(Fault::OccluderNotRemembered) {
                    slot(ls, i as u8)?;
                }
                return Ok(Seen::Hidden(true));
            }
        }
    }
    Ok(Seen::Yes)
}
