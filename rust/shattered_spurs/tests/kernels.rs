//! The 13 kernels, the sequence of them, and the draw words.
// Without the recompiled job or NEON, some of this has nothing to compare.
#![cfg_attr(not(all(have_recompiled, target_arch = "aarch64", feature = "neon")), allow(unused))]
mod support;
use shattered_spurs as imp;

use imp::job_84ab28ab::{Backend, Frame, Slot};
use imp::local_store::LocalStore;
use imp::rsx_words::{Words, draw_len};
use support::generate::*;
use support::oracle::{Mode, call, program};
use support::{Kernel, Random, Store, backends, cases, first_difference, parallel, slot_words};

/// The slot as the original leaves it in the local store.
fn write_slot(ls: &mut Store, at: u32, slot: &Slot) {
    put(ls, at, &slot_words(slot));
}

/// Every kernel on random inputs: the recompiled one, scalar Rust and NEON Rust
/// have to leave the same local store.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled job")]
fn kernels_are_the_recompiled_ones() {
    let backgrounds = backgrounds(&program());
    for rz in [false, true] {
        let mode = Mode::enter(rz);
        for kernel in Kernel::ALL {
            let count = cases(30_000);
            let wrong: [u64; 2] = parallel(count, |i| {
                let mut random = Random::new(i ^ (kernel as u64) << 40);
                let case = kernel_case(&mut random, &backgrounds[i as usize % 4], kernel);
                let mut right = case.ls.clone();
                let arguments = [S, case.slot_at, 0, 0, 0, 0];
                let outcome = call(&mode, &mut right, &mut [], (!0, 0, 0), kernel.entry(), arguments, STACK, i as u32, None);
                assert!(outcome.why == 0 && outcome.kept && outcome.log.is_empty(), "{kernel:?} {}: {}", case.text, outcome.why);
                let mut wrong = [0; 2];
                for &backend in backends() {
                    let (mut ls, mut slot) = (case.ls.clone(), case.slot);
                    kernel.run(backend, &mut LocalStore(&mut ls), &case.frame, &mut slot);
                    write_slot(&mut ls, case.slot_at, &slot);
                    if let Some(difference) = first_difference(&right[..COMPARED], &ls[..COMPARED]) {
                        eprintln!("{kernel:?} {backend:?} case {i} {}: {difference}", case.text);
                        wrong[backend as usize] += 1;
                    }
                }
                wrong
            });
            println!("{kernel:?}, float_rz={rz}: {count} cases, wrong [scalar, NEON]: {wrong:?}");
            assert_eq!(wrong, [0; 2]);
        }
    }
}

/// Scalar against NEON, without the recompiled job.
#[test]
#[cfg(all(target_arch = "aarch64", feature = "neon"))]
fn neon_kernels_are_the_scalar_ones() {
    let backgrounds = backgrounds(&support::store());
    for kernel in Kernel::ALL {
        let count = cases(30_000);
        let [wrong] = parallel(count, |i| {
            let mut random = Random::new(i ^ (kernel as u64) << 40 ^ 1 << 50);
            let case = kernel_case(&mut random, &backgrounds[i as usize % 4], kernel);
            let [scalar, neon] = [Backend::Scalar, Backend::Neon].map(|backend| {
                let (mut ls, mut slot) = (case.ls.clone(), case.slot);
                kernel.run(backend, &mut LocalStore(&mut ls), &case.frame, &mut slot);
                (ls, slot)
            });
            let same = scalar == neon;
            if !same { eprintln!("{kernel:?} case {i} {}: {:?}", case.text, first_difference(&scalar.0[..], &neon.0[..])) }
            [u64::from(!same)]
        });
        println!("{kernel:?}: {count} cases, NEON differs from scalar: {wrong}");
        assert_eq!(wrong, 0);
    }
}

/// Runs a kernel on an input made by hand, with every backend, and the recompiled
/// one if it is there. All have to agree.
fn run(kernel: Kernel, ls: &Store, frame: &Frame, slot: &Slot) -> (Store, Slot) {
    let results: Vec<_> = backends().iter().map(|&backend| {
        let (mut ls, mut slot) = (ls.clone(), *slot);
        kernel.run(backend, &mut LocalStore(&mut ls), frame, &mut slot);
        (ls, slot)
    }).collect();
    assert!(results.iter().all(|result| *result == results[0]), "{kernel:?}: the backends differ");
    #[cfg(have_recompiled)]
    for rz in [false, true] {
        let mut right = ls.clone();
        put(&mut right, P, &[0, 0, 0, frame.features, frame.stride, frame.cull]);
        put(&mut right, P + 0x30, frame.clip.as_flattened());
        put(&mut right, S + 0x58, &slot_words(slot));
        let mut ours = results[0].0.clone();
        ours[P as usize..P as usize + 0x70].copy_from_slice(&right[P as usize..P as usize + 0x70]);
        write_slot(&mut ours, S + 0x58, &results[0].1);
        let outcome = call(&Mode::enter(rz), &mut right, &mut [], (!0, 0, 0), kernel.entry(), [S, S + 0x58, 0, 0, 0, 0], STACK, 1, None);
        assert!(outcome.why == 0 && outcome.kept);
        assert_eq!(first_difference(&right[..COMPARED], &ours[..COMPARED]), None, "{kernel:?} differs from the recompiled one");
    }
    results.into_iter().next().unwrap()
}
fn set_vectors(ls: &mut Store, at: u32, vectors: [[f32; 3]; 4]) {
    for (v, vector) in vectors.iter().enumerate() {
        for (k, x) in vector.iter().enumerate() {
            put(ls, at + 4 * v as u32 + 16 * k as u32, &[x.to_bits()]);
        }
    }
}
fn words<const N: usize>(ls: &mut Store, at: u32, step: u32) -> [u32; N] {
    std::array::from_fn(|i| LocalStore(ls).word(at + step * i as u32))
}

/// K1 to K5 of the test matrix.
#[test]
fn directions_unpack_and_pack() {
    let (mut ls, mut frame, slot) = plain_kernel(&program());
    (frame.features, frame.stride) = (0x8_0004, 16);
    put(&mut ls, VERTICES + 48, &[0, 0x7FDF_F800, 0x8020_0400, 0x0000_03FF]);
    let (mut out, _) = run(Kernel::Unpack, &ls, &frame, &slot);
    let vector = |ls: &mut Store, v: u32| words::<3>(ls, frame.directions + 4 * v, 16);
    assert_eq!(vector(&mut out, 0), [0x3A00_1002, 0x3A00_1002, 0x3A80_2008]);
    assert_eq!(vector(&mut out, 1), [0x3A00_1002, 0x3F7F_FFFF, 0x3F7F_FFFF]);
    assert_eq!(vector(&mut out, 2), [0xBF7F_FFFF; 3]);

    set_vectors(&mut ls, frame.directions, [[0., 0., 0.], [1., 0., 0.], [-1., 1., -1.], [0., 0., 1.]]);
    let (mut out, _) = run(Kernel::WriteXyz, &ls, &frame, &slot);
    assert_eq!(words(&mut out, OUT_VERTICES + 12, 16), [0xFFFF_FFFF, 0xFFFF_FBFF, 0x801F_FC00, 0x7FFF_FFFF]);
}

/// K6 to K9.
#[test]
fn clip_vectors() {
    let (mut ls, mut frame, slot) = plain_kernel(&program());
    for (row, column) in [(0, 0), (1, 1), (2, 2), (2, 3)] {
        frame.clip[row][column] = 1f32.to_bits();
    }
    set_vectors(&mut ls, VERTICES, [[0.5, 0.25, 2.], [3., -3., 1.], [1., 1., -1.], [2., 1., 0.]]);
    let (mut out, _) = run(Kernel::Clip, &ls, &frame, &slot);
    let vertex = |ls: &mut Store, v: u32| words::<4>(ls, SCRATCH + 16 * v, 4);
    assert_eq!(vertex(&mut out, 0), [0x3E7F_F800, 0x3DFF_F800, 0, 0]);
    assert_eq!(vertex(&mut out, 1), [0x403F_FA00, 0xC03F_FA00, 9, 0]);
    assert_eq!(vertex(&mut out, 2), [0xBF7F_F800, 0xBF7F_F800, 0x8000_0025, 0]);
    assert_eq!(vertex(&mut out, 3)[2], 0, "w = 0 clears the plane flags");

    // w = 0 and z < 0: only the flag for "behind" stays.
    frame.clip[2][3] = 0;
    set_vectors(&mut ls, VERTICES, [[1., 1., -1.]; 4]);
    let (mut out, _) = run(Kernel::Clip, &ls, &frame, &slot);
    assert_eq!(vertex(&mut out, 0)[2], 0x8000_0000);
}

/// Culls triangles of V0 (0,0), V1 (1,0), V2 (0,1), and V3, which is outside.
fn cull(kernel: Kernel, flags: u32, base: u16, indices: &[u16]) -> (u32, Vec<u16>) {
    let (mut ls, mut frame, mut slot) = plain_kernel(&program());
    (frame.cull, slot.index_count, slot.index_base) = (flags, indices.len() as u32, base.into());
    for (v, vertex) in [[0f32, 0.], [1., 0.], [0., 1.], [-2., 0.]].iter().enumerate() {
        put(&mut ls, SCRATCH + 16 * v as u32, &[vertex[0].to_bits(), vertex[1].to_bits(), if v == 3 { 2 } else { 0 }]);
    }
    for (i, index) in indices.iter().enumerate() {
        LocalStore(&mut ls).set_half(INDICES + 2 * i as u32, index.wrapping_add(base));
    }
    let (mut out, slot) = run(kernel, &ls, &frame, &slot);
    let out = (0..indices.len() as u32).map(|i| LocalStore(&mut out).half(INDICES + 2 * i)).collect();
    (slot.visible, out)
}

/// B1 to B9.
#[test]
fn cull_vectors() {
    use Kernel::{CullBack, CullFrustum};
    const FRONT: [u16; 3] = [0, 1, 2];
    const BACK: [u16; 3] = [0, 2, 1];
    const GONE: [u16; 3] = [0xFFFF; 3];
    let list = |triangles: &[[u16; 3]]| triangles.concat();
    assert_eq!(cull(CullBack, 5, 0, &list(&[FRONT, BACK])), (3, list(&[FRONT, BACK])));
    assert_eq!(cull(CullBack, 3, 0, &list(&[FRONT, BACK])), (3, list(&[BACK, BACK])));
    assert_eq!(cull(CullBack, 3, 0, &[0, 1, 1]).0, 0);
    assert_eq!(cull(CullBack, 5, 0, &[0, 1, 1]).0, 3);
    let mut nine = [BACK; 9];
    (nine[0], nine[8]) = (FRONT, FRONT);
    let mut kept = [GONE; 9];
    (kept[0], kept[8]) = (FRONT, FRONT);
    assert_eq!(cull(CullBack, 5, 0, &list(&nine)), (27, list(&kept)));
    nine[0] = BACK;
    let mut kept = [GONE; 9];
    (kept[0], kept[8]) = (FRONT, FRONT);
    let (count, out) = cull(CullBack, 5, 0, &list(&nine));
    assert_eq!((count, &out[..24]), (3, &list(&kept)[..24]));
    for n in 0..3 {
        assert_eq!(cull(CullBack, 5, 0, &FRONT[..n]), (0, FRONT[..n].to_vec()));
    }
    assert_eq!(cull(CullBack, 5, 0, &[0, 1, 2, 0, 1]).0, 3, "what is left over is dropped");
    for base in [1, 0x1234, 0xFFFF] {
        assert_eq!(cull(CullBack, 5, base, &list(&nine)).0, 3);
    }
    assert_eq!(cull(CullFrustum, 1, 0, &[3, 3, 3, 0, 1, 2]), (3, vec![0, 1, 2, 0, 1, 2]));
    // The original never ends without a triangle, so this one is only Rust's.
    let (mut ls, frame, mut slot) = plain_kernel(&support::store());
    imp::cull::cull_frustum(&mut LocalStore(&mut ls), &frame, &mut slot);
    assert_eq!(slot.visible, 0);
}

fn draw(ls: &mut Store, count: u32, offset: u32) -> Vec<u32> {
    let mut store = LocalStore(ls);
    let mut words = Words::new(&mut store, SCRATCH);
    words.draw(count, offset);
    let end = words.at;
    (SCRATCH..end).step_by(4).map(|at| store.word(at)).collect()
}

/// D1 to D4.
#[test]
fn draw_vectors() {
    let mut ls = support::store();
    let words = draw(&mut ls, 3, 0x100);
    assert_eq!((words.len(), &words[7..9]), (11, &[0x4004_1824, 0x0200_0000][..]));
    assert_eq!(words[..7], [0x0004_1714, 0, 0x0008_181C, 0x100, 0x10, 0x0004_1808, 5]);
    let words = draw(&mut ls, 300, 0x102);
    assert_eq!((words.len(), &words[7..11]), (13, &[0x0004_1824, 0x3E00_0000, 0x4004_1824, 0xEC00_003F][..]));
    assert_eq!(draw(&mut ls, 600, 0x180)[7..11], [0x400C_1824, 0xFF00_0000, 0xFF00_0100, 0x5700_0200]);
    assert_eq!(draw(&mut ls, 0x7_FF00, 0).len(), 2057);
    assert_eq!(draw(&mut ls, 0x7_FF01, 0).len(), 2059);
}

/// The draw words against the recompiled function, and their length.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled job")]
fn draw_words_are_the_recompiled_ones() {
    let program = program();
    for rz in [false, true] {
        let mode = Mode::enter(rz);
        let count = cases(6_000);
        let [wrong, split] = parallel(count, |i| {
            let mut random = Random::new(i ^ 77 << 40);
            let indices = match random.below(4) {
                0 => 1 + random.below(300),
                1 => 1 + random.below(20_000),
                2 => 0x7_FF00 * (1 + random.below(3)) + random.below(3),
                _ => 1 + random.below(3 * 0x7_FF00),
            };
            let offset = (2 * random.below(0x1000_0000)) & if random.percent(50) { !127 } else { !0 };
            let mut right = program.clone();
            let start = SCRATCH + 4 * random.below(8);
            put(&mut right, S, &[start; 3]);
            let mut ls = right.clone();
            let outcome = call(&mode, &mut right, &mut [], (!0, 0, 0), 0x5188, [S, 5, indices, 1, 0, offset], STACK, i as u32, None);
            assert!(outcome.why == 0 && outcome.kept);
            let mut store = LocalStore(&mut ls);
            let mut words = Words::new(&mut store, start);
            words.draw(indices, offset);
            let end = words.at;
            put(&mut ls, S + 8, &[end]);
            assert_eq!(end - start, 4 * draw_len(indices, offset), "{indices} indices at {offset:X}");
            let same = right[..COMPARED] == ls[..COMPARED];
            [u64::from(!same), u64::from(indices > 0x7_FF00)]
        });
        println!("draw words, float_rz={rz}: {count} cases, {split} of them split, wrong: {wrong}");
        assert_eq!(wrong, 0);
        assert!(split > 0);
    }
}
