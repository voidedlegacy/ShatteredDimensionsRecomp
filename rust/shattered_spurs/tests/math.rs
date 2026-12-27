//! SPU arithmetic against the recompiler's helpers: 13 operations, and the forms
//! that only this library has.
// Without the recompiled job or NEON, some of this has nothing to compare.
#![cfg_attr(not(all(have_recompiled, target_arch = "aarch64", feature = "neon")), allow(unused))]
mod support;
use shattered_spurs as imp;

use imp::math::{self, Arith, Exact, Scalar, exact};
use support::oracle::Mode;
use support::{Random, cases, parallel};

/// The vectors of `docs/wave3_spurs_jobs.md`.
#[test]
fn fixed_vectors() {
    type Three = fn(u32, u32, u32) -> u32;
    for fma in [math::fma as Three, exact::fma] {
        for ([x, y, z], result) in [
            ([0x3F80_0001, 0x3F80_0001, 0], 0x3F80_0002),
            ([0x3F80_0001, 0x3F80_0001, 0xBF80_0000], 0x3480_0000),
            ([0, 0x7FFF_FFFF, 0x4000_0000], 0x4000_0000),
            ([0x7F80_0000, 0x3F80_0000, 0], 0x7F80_0000),
            ([0x7FFF_FFFF, 0x4000_0000, 0], 0x7FFF_FFFF),
            ([0x0080_0000, 0xBF00_0000, 0], 0),
        ] {
            assert_eq!(fma(x, y, z), result, "{x:08X} · {y:08X} + {z:08X}");
        }
    }
    for fa in [math::fa, exact::fa] {
        assert_eq!(fa(0x3F80_0000, 0xB380_0000), 0x3F7F_FFFF);
        assert_eq!(fa(0x7F7F_FFFF, 0x7F7F_FFFF), 0x7FFF_FFFF);
        assert_eq!(fa(0x8000_0000, 0x8000_0000), 0);
        assert_eq!(fa(0x3F80_0000, 0xBF80_0000), 0);
    }
    for (x, result) in [(0x3F80_0000, 0x3F7F_F800), (0x4040_0000, 0x3EAA_A800), (0xC000_0000, 0xBEFF_F800), (0, 0x7FFF_F800)] {
        assert_eq!(math::recip(x), result);
    }
    for (x, result) in [(0x3F80_0000, 0x3F80_0000), (0x4000_0000, 0x3F35_04F3), (0x4080_0000, 0x3F00_0000), (0, 0x7FFF_FFFF)] {
        assert_eq!(math::rsqrt(x), result);
    }
    for byte in 0..=255u8 {
        assert_eq!(math::from_byte(byte), f32::from(byte).to_bits());
    }
}

/// Three operands: any, and often near cancellation or the ends of the range.
fn operands(random: &mut Random, n: usize) -> [Vec<u32>; 3] {
    let mut array = || (0..n).map(|_| { let class = random.below(4); random.number(class) }).collect::<Vec<_>>();
    let [a, mut b, mut c] = [array(), array(), array()];
    for i in 0..n {
        match random.below(6) {
            0 => c[i] = exact::fm(a[i], b[i]) ^ math::SIGN ^ random.below(3),
            1 => b[i] = a[i] ^ math::SIGN ^ random.below(4),
            2 => {
                let field = |x: u32| (x >> 23 & 255) as i32;
                let near = field(a[i]) + field(b[i]) - 157 + random.below(60) as i32;
                c[i] = c[i] & 0x807F_FFFF | (near.clamp(0, 255) as u32) << 23;
            }
            _ => {}
        }
    }
    [a, b, c]
}

const BLOCK: usize = 1 << 14;

/// Runs an `Arith` operation over arrays; the second array says which lanes it
/// vouches for.
fn lanes<A: Arith>(a: &mut A, [x, y, z]: &[Vec<u32>; 3], f: impl Fn(&mut A, [A::F; 3], [A::U; 3]) -> A::U) -> (Vec<u32>, u64) {
    let (mut out, mut refused) = (vec![], 0);
    for i in (0..x.len()).step_by(4) {
        let u = [x, y, z].map(|v| {
            let quad: [u8; 16] = std::array::from_fn(|k| v[i + k / 4].to_be_bytes()[k % 4]);
            a.load(quad)
        });
        let n = u.map(|u| a.float(u));
        let r = f(a, n, u);
        let quad = a.store(r);
        refused += u64::from(!a.exact());
        out.extend((0..4).map(|k| u32::from_be_bytes(quad[4 * k..4 * k + 4].try_into().unwrap())));
    }
    (out, refused)
}

#[cfg(have_recompiled)]
mod recompiled {
    use super::*;
    use support::oracle::Operation;

    macro_rules! declare { ($($name:ident)*) => { unsafe extern "C" {
        pub fn oracle_fpcr() -> u64;
        fn oracle_set_fpcr(v: u64);
        $(fn $name(a: *const u32, b: *const u32, c: *const u32, r: *mut u32, n: u32);)*
    } } }
    declare!(oracle_fma oracle_fnms oracle_fms oracle_fa oracle_fs oracle_fm oracle_recip oracle_rsqrt_estimate
             oracle_from_i31 oracle_from_u32 oracle_to_i31 oracle_gt oracle_eq
             oracle_fma_ref oracle_fnms_ref oracle_fms_ref oracle_fa_ref oracle_fs_ref oracle_fm_ref);

    pub fn run(f: Operation, [a, b, c]: &[Vec<u32>; 3], truncating: bool) -> Vec<u32> {
        let mut out = vec![0; a.len()];
        // SAFETY: arrays of the same size, a multiple of four.
        unsafe {
            let before = oracle_fpcr();
            if truncating { oracle_set_fpcr(0x01C0_0000) }
            f(a.as_ptr(), b.as_ptr(), c.as_ptr(), out.as_mut_ptr(), a.len() as u32);
            oracle_set_fpcr(before);
        }
        out
    }

    type One = fn(u32, u32, u32) -> u32;
    fn mask(yes: bool) -> u32 { if yes { !0 } else { 0 } }
    /// name, the recompiler's helper, its slow reference, through f64, with integers
    pub const OPERATIONS: [(&str, Operation, Option<Operation>, One, One); 13] = [
        ("fma", oracle_fma, Some(oracle_fma_ref), math::fma, exact::fma),
        ("fnms", oracle_fnms, Some(oracle_fnms_ref), math::fnms, |x, y, z| exact::fma(x ^ math::SIGN, y, z)),
        ("fms", oracle_fms, Some(oracle_fms_ref), math::fms, |x, y, z| exact::fma(x, y, z ^ math::SIGN)),
        ("fa", oracle_fa, Some(oracle_fa_ref), |x, y, _| math::fa(x, y), |x, y, _| exact::fa(x, y)),
        ("fs", oracle_fs, Some(oracle_fs_ref), |x, y, _| math::fs(x, y), |x, y, _| exact::fa(x, y ^ math::SIGN)),
        ("fm", oracle_fm, Some(oracle_fm_ref), |x, y, _| math::fm(x, y), |x, y, _| exact::fm(x, y)),
        ("recip", oracle_recip, None, |x, _, _| math::recip(x), |x, _, _| math::recip(x)),
        ("rsqrt estimate", oracle_rsqrt_estimate, None, |x, _, _| math::rsqrt_estimate(x), |x, _, _| math::rsqrt_estimate(x)),
        ("from i31", oracle_from_i31, None, |x, _, _| math::from_i31(x), |x, _, _| exact::from_i31(x)),
        ("from u8", oracle_from_u32, None, |x, _, _| math::from_byte(x as u8), |x, _, _| f32::from(x as u8).to_bits()),
        ("to i31", oracle_to_i31, None, |x, _, _| math::to_i31(x), |x, _, _| exact::to_i31(x)),
        ("gt", oracle_gt, None, |x, y, _| mask(math::gt(x, y)), |x, y, _| mask(exact::gt(x, y))),
        ("eq", oracle_eq, None, |x, y, _| mask(!math::gt(x, y) && !math::gt(y, x)), |x, y, _| mask(exact::eq(x, y))),
    ];
}

/// Both scalar forms against the helpers, one operation at a time.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled job")]
fn scalar_is_the_recompiled_arithmetic() {
    #[cfg(have_recompiled)]
    for rz in [false, true] {
        use recompiled::{OPERATIONS, run};
        let mode = Mode::enter(rz);
        let blocks = cases(1500);
        let wrong: [u64; 13] = parallel(blocks, |case| {
            let mut input = operands(&mut Random::new(case + 1), BLOCK);
            let mut wrong = [0; 13];
            for (wrong, (name, helper, reference, through_f64, integers)) in wrong.iter_mut().zip(OPERATIONS) {
                if name == "from u8" { input[0].iter_mut().for_each(|x| *x &= 255) }
                let right = run(helper, &input, mode.rz);
                if let Some(reference) = reference {
                    assert_eq!(right, run(reference, &input, mode.rz), "{name}: the helpers disagree with each other");
                }
                for (i, &right) in right.iter().enumerate() {
                    let [x, y, z] = [0, 1, 2].map(|k| input[k][i]);
                    for f in [through_f64, integers] {
                        let got = f(x, y, z);
                        if got != right {
                            if *wrong == 0 { eprintln!("{name} {x:08X} {y:08X} {z:08X}: {got:08X}, not {right:08X}") }
                            *wrong += 1;
                        }
                    }
                }
            }
            wrong
        });
        println!("scalar, float_rz={rz}: 13 operations x {} values x 2 forms, wrong: {wrong:?}", blocks * BLOCK as u64);
        assert_eq!(wrong, [0; 13]);
    }
}

/// The scalar form gives the same bits in a thread that truncates. Nothing relies
/// on it: `run` sets the default mode. But it would be a trap.
#[test]
#[cfg(all(target_arch = "aarch64", feature = "neon"))]
fn scalar_does_not_depend_on_the_mode() {
    let blocks = cases(300);
    let [wrong] = parallel(blocks, |case| {
        let input = operands(&mut Random::new(case ^ 0x5555), BLOCK);
        let all = |input: &[Vec<u32>; 3]| lanes(&mut Scalar::new(), std::hint::black_box(input), |a, [x, y, z], _| {
            let (p, q) = (a.fma(x, y, z), a.fa(x, y));
            a.xor(p, q)
        }).0;
        let right = all(&input);
        let got = imp::simd_aarch64::scope(|_| all(&input));
        [u64::from(right != got)]
    });
    println!("scalar in the truncating mode: {} values, wrong blocks: {wrong}", blocks * BLOCK as u64);
    assert_eq!(wrong, 0);
}

/// Every operation of the NEON form, against the integer form, wherever it does
/// not ask for that itself.
#[test]
#[cfg(all(target_arch = "aarch64", feature = "neon"))]
fn neon_is_exact_or_says_so() {
    use imp::simd_aarch64::scope;
    let blocks = cases(1500);
    /// One operation: `F`s and `U`s in, `U` out.
    macro_rules! compare {
        ($input:expr, $counts:expr, $at:expr, |$a:ident, $n:ident, $u:ident| $body:expr) => {{
            let input = $input;
            let (right, _) = lanes(&mut Exact::new(), input, |$a, $n, $u| $body);
            // Lane groups that were refused are not compared, but counted.
            let mut wrong = 0;
            let mut refused = 0;
            for i in (0..input[0].len()).step_by(4) {
                let four = [0, 1, 2].map(|k| input[k][i..i + 4].to_vec());
                let (got, no) = scope(|a| lanes(a, &four, |$a, $n, $u| $body));
                refused += no;
                if no == 0 && got != right[i..i + 4] {
                    if wrong == 0 { eprintln!("{} {four:08X?}: {got:08X?}, not {:08X?}", stringify!($body), &right[i..i + 4]) }
                    wrong += 1;
                }
            }
            $counts[$at] += wrong;
            $counts[$at + 1] += refused;
        }};
    }
    let counts: [u64; 28] = parallel(blocks / 4 + 1, |case| {
        let input = &operands(&mut Random::new(case ^ 0xAAAA_0000), BLOCK);
        let mut c = [0; 28];
        compare!(input, c, 0, |a, n, _u| { let r = a.fma(n[0], n[1], n[2]); a.bits(r) });
        compare!(input, c, 2, |a, n, _u| { let r = a.fms(n[0], n[1], n[2]); a.bits(r) });
        compare!(input, c, 4, |a, n, _u| { let r = a.fa(n[0], n[1]); a.bits(r) });
        compare!(input, c, 6, |a, n, _u| { let r = a.fs(n[0], n[1]); a.bits(r) });
        compare!(input, c, 8, |a, n, _u| { let r = a.fm(n[0], n[1]); a.bits(r) });
        // The estimate itself may leave the range; the product shows it.
        compare!(input, c, 10, |a, n, _u| { let r = a.recip(n[0]); let r = a.fm(r, n[1]); a.bits(r) });
        compare!(input, c, 12, |a, n, _u| { let r = a.rsqrt(n[0]); a.bits(r) });
        compare!(input, c, 14, |a, _n, u| { let r = a.i31_to_float(u[0]); a.bits(r) });
        compare!(input, c, 16, |a, n, _u| { a.small(n[0]); a.to_i31(n[0]) });
        compare!(input, c, 18, |a, n, _u| { a.small(n[0]); a.small(n[1]); a.gt(n[0], n[1]) });
        compare!(input, c, 20, |a, n, _u| { a.small3(n); let r = a.fma_small(n[0], n[1], n[2]); a.bits(r) });
        compare!(input, c, 22, |a, n, _u| { a.small(n[0]); a.small(n[1]); let r = a.fm_small(n[0], n[1]); a.bits(r) });
        compare!(input, c, 24, |a, n, _u| { let r = a.fa(n[0], n[1]); let r = a.rotate::<1>(r); a.bits(r) });
        compare!(input, c, 26, |a, _n, u| { let [x, y, _, _] = a.transpose([u[0], u[1], u[2], u[0]]); let y = a.shr::<9>(y); a.xor(x, y) });
        c
    });
    let groups = (blocks / 4 + 1) * BLOCK as u64 / 4;
    println!("NEON: 14 operations x {groups} groups of four; wrong, refused: {counts:?}");
    for pair in counts.chunks(2) {
        assert_eq!(pair[0], 0);
        assert!(pair[1] < groups, "every group was refused, so nothing was compared");
    }
    let words: Vec<u8> = (0..=255).collect();
    for four in words.chunks_exact(4) {
        let four: [u8; 4] = four.try_into().unwrap();
        let quad = scope(|a| { let v = a.bytes_to_float(four); let v = a.bits(v); a.store(v) });
        assert_eq!(quad.to_vec(), four.iter().flat_map(|&b| math::from_byte(b).to_be_bytes()).collect::<Vec<_>>());
    }
}

/// The mode of the thread is as before, after a scope inside of a scope as well.
#[test]
#[cfg(all(target_arch = "aarch64", feature = "neon", have_recompiled))]
fn the_mode_is_put_back() {
    // SAFETY: reads a register.
    let oracle_fpcr = || unsafe { recompiled::oracle_fpcr() };
    let before = oracle_fpcr();
    imp::simd_aarch64::scope(|_| {
        assert_eq!(oracle_fpcr(), imp::simd_aarch64::TRUNCATING);
        imp::simd_aarch64::scope(|_| ());
        assert_eq!(oracle_fpcr(), imp::simd_aarch64::TRUNCATING);
    });
    assert_eq!(oracle_fpcr(), before);
    let _ = Mode::enter(false);
}
