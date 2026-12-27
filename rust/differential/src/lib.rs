//! Compares Rust replacements with the recompiled originals (see `tests/`).
//!
//! To add a function: list it in `build.rs`, give it an entry in
//! `src/harness.cpp`, and call [`compare`] with a generator for its inputs.

pub mod harness;

pub use shattered_core::guest::PpuContext;
use std::ops::Range;

/// A small, seeded generator (SplitMix64), so every failure can be repeated.
pub struct Random(pub u64);

impl Random {
    /// The next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number below `limit`.
    pub fn below(&mut self, limit: u32) -> u32 {
        (self.next_u64() % u64::from(limit)) as u32
    }

    /// A register file full of garbage: whatever a function does not set has to
    /// come out unchanged, and nothing may depend on it.
    pub fn context(&mut self) -> PpuContext {
        let mut c = PpuContext::default();
        c.gpr.fill_with(|| self.next_u64());
        c.fpr.fill_with(|| self.next_u64() as i64 as f64); // never NaN, which is not equal to itself
        c.vr.iter_mut().for_each(|v| v.0.fill_with(|| self.next_u64() as u8));
        (c.cr, c.xer) = (self.next_u64() as u32, self.next_u64() as u32);
        (c.fpscr, c.vscr, c.vrsave) = (self.next_u64() as u32, self.next_u64() as u32, self.next_u64() as u32);
        (c.lr, c.ctr, c.cia, c.thread_id) = (self.next_u64(), self.next_u64(), self.next_u64(), self.next_u64());
        (c.reserve_addr, c.reserve_value) = (self.next_u64(), self.next_u64());
        c.reserve_valid = self.next_u64() as i32;
        c
    }
}

/// The first register two register files differ in, if any. Bit for bit: a NaN
/// in a floating-point register has to have the same payload.
pub fn difference(rust: &PpuContext, original: &PpuContext) -> Option<String> {
    for i in 0..32 {
        if rust.gpr[i] != original.gpr[i] {
            return Some(format!("r{i}: {:#x}, original {:#x}", rust.gpr[i], original.gpr[i]));
        }
        if rust.fpr[i].to_bits() != original.fpr[i].to_bits() {
            return Some(format!("f{i}: {:#x}, original {:#x}", rust.fpr[i].to_bits(), original.fpr[i].to_bits()));
        }
        if rust.vr[i] != original.vr[i] {
            return Some(format!("v{i}: {:x?}, original {:x?}", rust.vr[i].0, original.vr[i].0));
        }
    }
    let others = |c: &PpuContext| {
        [
            ("cr", c.cr.into()), ("lr", c.lr), ("ctr", c.ctr), ("xer", c.xer.into()), ("fpscr", c.fpscr.into()),
            ("vscr", c.vscr.into()), ("cia", c.cia), ("thread_id", c.thread_id), ("reserve_addr", c.reserve_addr),
            ("reserve_value", c.reserve_value), ("reserve_valid", c.reserve_valid as u64), ("vrsave", c.vrsave.into()),
        ]
    };
    others(rust).into_iter().zip(others(original)).find(|(a, b)| a != b)
        .map(|((name, a), (_, b))| format!("{name}: {a:#x}, original {b:#x}"))
}

/// Where a function leaves its result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Returns {
    /// Nowhere: it is all in memory.
    Nothing,
    /// In r3.
    R3,
    /// In f1.
    F1,
}

/// [`difference`] in what a caller may use after a call: the registers the ABI
/// keeps, and the result. The rest is scratch: r0, r3 to r12, f0 to f13, CR0,
/// CR1, CR5 to CR7, CTR and XER.
pub fn difference_after_call(rust: &PpuContext, original: &PpuContext, returns: Returns) -> Option<String> {
    let mut expected = original.clone();
    expected.gpr[0] = rust.gpr[0];
    expected.gpr[3..13].copy_from_slice(&rust.gpr[3..13]);
    expected.fpr[..14].copy_from_slice(&rust.fpr[..14]);
    match returns {
        Returns::Nothing => {}
        Returns::R3 => expected.gpr[3] = original.gpr[3],
        Returns::F1 => expected.fpr[1] = original.fpr[1],
    }
    expected.cr = original.cr & 0x00FF_F000 | rust.cr & 0xFF00_0FFF;
    (expected.ctr, expected.xer) = (rust.ctr, rust.xer);
    difference(rust, &expected)
}

/// Runs both versions from the same registers and memory. They must agree on
/// every register, all of memory, and what they asked of the runtime; the error
/// says what they do not agree on.
///
/// `run(context, memory, rust)` runs one version and returns that last part.
/// Memory is left as Rust left it.
pub fn try_compare<T: PartialEq + std::fmt::Debug>(
    what: &str,
    context: &PpuContext,
    memory: &mut [u64],
    run: impl FnMut(&mut PpuContext, &mut [u64], bool) -> T,
) -> Result<PpuContext, String> {
    let all = 0..memory.len();
    try_compare_within(what, context, memory, &[all], run)
}

/// [`try_compare`] that only saves, restores and compares these ranges of words,
/// for functions whose memory is far apart. A stray write elsewhere stays where
/// it is: look for one when the test is done (see `harness::Arena::finish`).
pub fn try_compare_within<T: PartialEq + std::fmt::Debug>(
    what: &str,
    context: &PpuContext,
    memory: &mut [u64],
    ranges: &[Range<usize>],
    mut run: impl FnMut(&mut PpuContext, &mut [u64], bool) -> T,
) -> Result<PpuContext, String> {
    let save = |memory: &[u64]| ranges.iter().map(|r| memory[r.clone()].to_vec()).collect::<Vec<_>>();
    let before = save(memory);
    let (mut original, mut rust) = (context.clone(), context.clone());
    let original_calls = run(&mut original, memory, false);
    let original_memory = save(memory);
    for (range, words) in ranges.iter().zip(&before) {
        memory[range.clone()].copy_from_slice(words);
    }
    let rust_calls = run(&mut rust, memory, true);

    if let Some(register) = difference(&rust, &original) {
        return Err(format!("{what}: registers differ: {register}"));
    }
    for (range, original) in ranges.iter().zip(&original_memory) {
        if let Some(i) = (0..original.len()).find(|&i| memory[range.start + i] != original[i]) {
            return Err(format!("{what}: memory differs in the 8 bytes at {:#x}", (range.start + i) * 8));
        }
    }
    if rust_calls != original_calls {
        return Err(format!("{what}: runtime calls differ: {rust_calls:?}, original {original_calls:?}"));
    }
    Ok(original)
}

/// [`try_compare`], failing the test on a difference.
pub fn compare<T: PartialEq + std::fmt::Debug>(
    what: &str,
    context: &PpuContext,
    memory: &mut [u64],
    run: impl FnMut(&mut PpuContext, &mut [u64], bool) -> T,
) -> PpuContext {
    try_compare(what, context, memory, run).unwrap_or_else(|error| panic!("{error}"))
}
