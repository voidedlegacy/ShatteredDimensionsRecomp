//! The PS3 side as Rust sees it: big-endian guest memory and PPU registers.

use std::mem::{offset_of, size_of};
use std::sync::atomic::{AtomicPtr, AtomicU8, AtomicU16, AtomicU32, AtomicU64, Ordering};

/// Guest memory. Addresses are 32-bit guest addresses, values are in host order.
///
/// Reads acquire and writes release, as in the recompiled code: the PS3's PPU
/// runs in order, and the game shares data between threads relying on that.
pub trait GuestMemory {
    /// Reads one byte.
    fn read_u8(&self, address: u32) -> u8;
    /// Reads a big-endian 16-bit value.
    fn read_u16(&self, address: u32) -> u16;
    /// Reads a big-endian 32-bit value.
    fn read_u32(&self, address: u32) -> u32;
    /// Reads a big-endian 64-bit value.
    fn read_u64(&self, address: u32) -> u64;
    /// Writes one byte.
    fn write_u8(&self, address: u32, value: u8);
    /// Writes a big-endian 16-bit value.
    fn write_u16(&self, address: u32, value: u16);
    /// Writes a big-endian 32-bit value.
    fn write_u32(&self, address: u32, value: u32);
    /// Writes a big-endian 64-bit value.
    fn write_u64(&self, address: u32, value: u64);
}

/// Guest memory that can finish a PPU reservation (`lwarx` ... `stwcx.`).
pub trait ConditionalStore: GuestMemory {
    /// Stores `value` if the word still holds `expected` and the calling
    /// thread's reservation on it stands. Returns whether it was stored.
    fn store_conditional_u32(&self, address: u32, expected: u32, value: u32) -> bool;
}

/// The runtime's own accessors (`ShatteredMemoryOps` in the C header).
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(missing_docs)]
pub struct MemoryOps {
    pub read8: extern "C" fn(u64) -> u8,
    pub read16: extern "C" fn(u64) -> u16,
    pub read32: extern "C" fn(u64) -> u32,
    pub read64: extern "C" fn(u64) -> u64,
    pub write8: extern "C" fn(u64, u8),
    pub write16: extern "C" fn(u64, u16),
    pub write32: extern "C" fn(u64, u32),
    pub write64: extern "C" fn(u64, u64),
    /// `stwcx.`: nonzero if `value` replaced `expected`.
    pub store_conditional32: extern "C" fn(u64, u32, u32) -> i32,
}

/// What can send an ordinary write to the runtime from one moment to the next
/// (`ShatteredStoreGuards` in the C header). The runtime changes these while the
/// game runs, so they are read again for every write.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct StoreGuards {
    /// Nonzero while a diagnostic watches stores.
    pub store_watch: *const AtomicU32,
    /// Nonzero while a diagnostic guards the null page.
    pub null_sweep: *const AtomicU32,
    /// Null until an SPU first reserves memory, then one bit per 128-byte line:
    /// a write to a reserved line has to break the reservation.
    pub reserved_lines: *const AtomicPtr<u8>,
}

/// The running game's memory (`ShatteredGuestMemory` in the C header).
///
/// Ordinary accesses go straight to the mapping, under the same conditions as in
/// the recompiled code. The null page, device registers, anything past the end,
/// and whatever [`StoreGuards`] turns away go through the runtime, which gives
/// those addresses a meaning.
///
/// Copied into a local by each entry point: a write to guest memory could change
/// anything the compiler sees through a pointer, but not that.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RuntimeMemory {
    base: *mut u8,
    direct_read_span: i64,
    direct_write_span: i64,
    gcm_ref_address: u32,
    gcm_put_address: u32,
    ops: *const MemoryOps,
    guards: StoreGuards,
}

/// The direct range starts after the guest's null page.
const DIRECT_START: u32 = 0x1_0000;

impl RuntimeMemory {
    /// Describes a mapping.
    ///
    /// # Safety
    /// For as long as the value is used, `base + 0x10000` must start a mapping of
    /// which `direct_read_span` bytes are readable and `direct_write_span` bytes
    /// writable (0 turns direct access off), `base` must be 8-byte aligned, other
    /// threads may only access the mapping atomically or as the guest does, and
    /// `ops` and `guards` and all they point to must be valid.
    pub const unsafe fn new(
        base: *mut u8,
        [direct_read_span, direct_write_span]: [i64; 2],
        [gcm_ref_address, gcm_put_address]: [u32; 2],
        ops: *const MemoryOps,
        guards: StoreGuards,
    ) -> Self {
        Self { base, direct_read_span, direct_write_span, gcm_ref_address, gcm_put_address, ops, guards }
    }

    /// Host pointer for a `size`-byte read, if it may bypass the runtime.
    #[inline]
    fn direct(&self, address: u32, size: i64) -> Option<*mut u8> {
        let offset = i64::from(address.wrapping_sub(DIRECT_START));
        // SAFETY: `new` promises this range is mapped.
        (offset <= self.direct_read_span - size)
            .then(|| unsafe { self.base.add(address as usize) })
    }

    /// Host pointer for a `size`-byte write, if it may bypass the runtime.
    #[inline]
    fn direct_write(&self, address: u32, size: i64) -> Option<*mut u8> {
        let offset = i64::from(address.wrapping_sub(DIRECT_START));
        if offset > self.direct_write_span - size {
            return None;
        }
        // SAFETY: `new` promises the guards are valid, that the bitmap has a bit
        // for every line of the address space, and that this range is mapped.
        unsafe {
            let guards = &self.guards;
            if (*guards.store_watch).load(Ordering::Relaxed) | (*guards.null_sweep).load(Ordering::Relaxed) != 0 {
                return None;
            }
            let reserved = (*guards.reserved_lines).load(Ordering::Relaxed);
            let line = address >> 7;
            if !reserved.is_null()
                && AtomicU8::from_ptr(reserved.add(line as usize / 8)).load(Ordering::Relaxed) >> (line % 8) & 1 != 0
            {
                return None;
            }
            Some(self.base.add(address as usize))
        }
    }

    #[inline]
    fn ops(&self) -> &MemoryOps {
        // SAFETY: `new` promises `ops` is valid.
        unsafe { &*self.ops }
    }
}

/// Reads a big-endian value; aligned ones are single-copy atomic, as on Cell.
macro_rules! direct_read {
    ($pointer:expr, $int:ty, $atomic:ty) => {{
        let pointer = $pointer.cast::<$int>();
        // SAFETY: `direct` returned the pointer, so the bytes are mapped, and the
        // atomic path is only taken when it is aligned.
        <$int>::from_be(unsafe {
            if pointer.is_aligned() {
                <$atomic>::from_ptr(pointer).load(Ordering::Acquire)
            } else {
                pointer.read_unaligned()
            }
        })
    }};
}

/// Writes a big-endian value; aligned ones are single-copy atomic, as on Cell.
macro_rules! direct_write {
    ($pointer:expr, $value:expr, $int:ty, $atomic:ty) => {{
        let pointer = $pointer.cast::<$int>();
        let value = $value.to_be();
        // SAFETY: `direct_write` returned the pointer, so the bytes are mapped, and
        // the atomic path is only taken when it is aligned.
        unsafe {
            if pointer.is_aligned() {
                <$atomic>::from_ptr(pointer).store(value, Ordering::Release);
            } else {
                pointer.write_unaligned(value);
            }
        }
    }};
}

impl GuestMemory for RuntimeMemory {
    #[inline]
    fn read_u8(&self, address: u32) -> u8 {
        match self.direct(address, 1) {
            Some(p) => direct_read!(p, u8, AtomicU8),
            None => (self.ops().read8)(address.into()),
        }
    }
    #[inline]
    fn read_u16(&self, address: u32) -> u16 {
        match self.direct(address, 2) {
            Some(p) => direct_read!(p, u16, AtomicU16),
            None => (self.ops().read16)(address.into()),
        }
    }
    #[inline]
    fn read_u32(&self, address: u32) -> u32 {
        match self.direct(address, 4) {
            // The runtime watches for the game polling this word.
            Some(p) if address != self.gcm_ref_address => direct_read!(p, u32, AtomicU32),
            _ => (self.ops().read32)(address.into()),
        }
    }
    #[inline]
    fn read_u64(&self, address: u32) -> u64 {
        match self.direct(address, 8) {
            Some(p) => direct_read!(p, u64, AtomicU64),
            None => (self.ops().read64)(address.into()),
        }
    }
    #[inline]
    fn write_u8(&self, address: u32, value: u8) {
        match self.direct_write(address, 1) {
            Some(p) => direct_write!(p, value, u8, AtomicU8),
            None => (self.ops().write8)(address.into(), value),
        }
    }
    #[inline]
    fn write_u16(&self, address: u32, value: u16) {
        match self.direct_write(address, 2) {
            Some(p) => direct_write!(p, value, u16, AtomicU16),
            None => (self.ops().write16)(address.into(), value),
        }
    }
    #[inline]
    fn write_u32(&self, address: u32, value: u32) {
        match self.direct_write(address, 4) {
            // The runtime wakes the graphics thread when this word is written.
            Some(p) if address != self.gcm_put_address => direct_write!(p, value, u32, AtomicU32),
            _ => (self.ops().write32)(address.into(), value),
        }
    }
    #[inline]
    fn write_u64(&self, address: u32, value: u64) {
        match self.direct_write(address, 8) {
            Some(p) => direct_write!(p, value, u64, AtomicU64),
            None => (self.ops().write64)(address.into(), value),
        }
    }
}

impl ConditionalStore for RuntimeMemory {
    fn store_conditional_u32(&self, address: u32, expected: u32, value: u32) -> bool {
        (self.ops().store_conditional32)(address.into(), expected, value) != 0
    }
}

/// One VMX register, in guest byte order.
#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VectorRegister(pub [u8; 16]);

/// The PPU register file. Must match `ppu_context` in the generated
/// `ppu_recomp.h`; the C++ bridge checks the same offsets at compile time.
#[repr(C)]
#[derive(Clone, Debug, Default, PartialEq)]
#[allow(missing_docs)]
pub struct PpuContext {
    pub gpr: [u64; 32],
    pub fpr: [f64; 32],
    pub vr: [VectorRegister; 32],
    pub cr: u32,
    pub lr: u64,
    pub ctr: u64,
    pub xer: u32,
    pub fpscr: u32,
    pub vscr: u32,
    pub cia: u64,
    pub thread_id: u64,
    pub reserve_addr: u64,
    pub reserve_value: u64,
    pub reserve_valid: i32,
    pub vrsave: u32,
}

const _: () = {
    assert!(size_of::<PpuContext>() == 1104);
    assert!(offset_of!(PpuContext, fpr) == 256);
    assert!(offset_of!(PpuContext, vr) == 512);
    assert!(offset_of!(PpuContext, cr) == 1024);
    assert!(offset_of!(PpuContext, ctr) == 1040);
    assert!(offset_of!(PpuContext, xer) == 1048);
    assert!(offset_of!(PpuContext, cia) == 1064);
    assert!(offset_of!(PpuContext, vrsave) == 1100);
};

impl PpuContext {
    /// Sets condition field 0 as an integer compare does: the order of the
    /// operands, plus a copy of XER's summary-overflow bit.
    pub fn set_cr0(&mut self, order: std::cmp::Ordering) {
        self.set_cr_field(0, order);
    }

    /// The same for condition field `field`: 0 is the highest nibble, 7 the lowest.
    pub fn set_cr_field(&mut self, field: u32, order: std::cmp::Ordering) {
        let bits = match order {
            std::cmp::Ordering::Less => 8,
            std::cmp::Ordering::Greater => 4,
            std::cmp::Ordering::Equal => 2,
        };
        let shift = 28 - 4 * field;
        self.cr = (self.cr & !(0xF << shift)) | ((bits | (self.xer >> 31)) << shift);
    }

    /// Sets condition field `field` as a floating-point compare does: the last
    /// bit says that one of the operands is a NaN.
    pub fn set_cr_float(&mut self, field: u32, a: f64, b: f64) {
        let bits = match a.partial_cmp(&b) {
            Some(std::cmp::Ordering::Less) => 8,
            Some(std::cmp::Ordering::Greater) => 4,
            Some(std::cmp::Ordering::Equal) => 2,
            None => 1,
        };
        let shift = 28 - 4 * field;
        self.cr = (self.cr & !(0xF << shift)) | (bits << shift);
    }

    /// Sets XER's carry.
    pub fn set_carry(&mut self, carry: bool) {
        self.xer = self.xer & !(1 << 29) | u32::from(carry) << 29;
    }

    /// `a + b`, leaving the carry in XER.
    pub fn add_carrying(&mut self, a: u64, b: u64) -> u64 {
        let (sum, carry) = a.overflowing_add(b);
        self.set_carry(carry);
        sum
    }
}

/// What the game asks of the system besides memory.
pub trait System {
    /// The PPU's timebase register: 79.8 million ticks a second.
    fn timebase(&self) -> u64;
    /// Makes the system call that `c` describes: the number in r11, arguments
    /// from r3, the result in r3. The guest sees `c` while it lasts.
    fn syscall(&self, c: &mut PpuContext);
}

/// The runtime's own (`ShatteredSystemOps` in the C header).
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(missing_docs)]
pub struct SystemOps {
    pub timebase: extern "C" fn() -> u64,
    pub syscall: extern "C" fn(*mut PpuContext),
}

impl System for SystemOps {
    fn timebase(&self) -> u64 {
        (self.timebase)()
    }
    fn syscall(&self, c: &mut PpuContext) {
        (self.syscall)(c);
    }
}

/// Calls from Rust into guest code.
///
/// Whatever is called runs on `c` and on the game's memory, and may do anything:
/// change any state, or call the function that is calling. So nothing read from
/// memory before a call may be used after it, unless the original does so too.
pub trait GuestCalls {
    /// Calls the guest function whose address is in CTR. What runs for an address
    /// is looked up now, every time: the port replaces functions while the game
    /// runs. Returns when it and the tail calls it asked for are done.
    fn indirect(&self, c: &mut PpuContext);
    /// Calls a function of the same module, as a direct call in the original does.
    fn direct(&self, c: &mut PpuContext, address: u32);
    /// Runs the recompiled original of a function that Rust replaces, for what
    /// Rust leaves to it. What the original calls is the replacements again.
    fn original(&self, c: &mut PpuContext, address: u32);
}

/// The runtime's own (`ShatteredCallOps` in the C header).
#[repr(C)]
#[derive(Clone, Copy)]
#[allow(missing_docs)]
pub struct CallOps {
    pub indirect: extern "C" fn(*mut PpuContext),
    pub direct: extern "C" fn(*mut PpuContext, u32),
    pub original: extern "C" fn(*mut PpuContext, u32),
}

impl GuestCalls for CallOps {
    fn indirect(&self, c: &mut PpuContext) {
        (self.indirect)(c);
    }
    fn direct(&self, c: &mut PpuContext, address: u32) {
        (self.direct)(c, address);
    }
    fn original(&self, c: &mut PpuContext, address: u32) {
        (self.original)(c, address);
    }
}

/// Calls through a function descriptor: the word at `descriptor` is the code's
/// address, the next one the callee's r2. Arguments and LR are the caller's
/// business, and so is a frame: the callee saves r2's and LR's old values from
/// r1 up. r2 is the same again afterwards.
pub fn call_descriptor(c: &mut PpuContext, memory: &impl GuestMemory, calls: &impl GuestCalls, descriptor: u32) {
    let toc = c.gpr[2];
    c.ctr = memory.read_u32(descriptor).into();
    memory.write_u64((c.gpr[1] as u32).wrapping_add(0x28), toc);
    c.gpr[2] = memory.read_u32(descriptor.wrapping_add(4)).into();
    calls.indirect(c);
    c.gpr[2] = toc;
}

/// Plain memory from address 0 for unit tests; an access past the end fails.
#[cfg(test)]
pub(crate) struct Ram(pub std::cell::RefCell<Vec<u8>>);

#[cfg(test)]
impl Ram {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(std::cell::RefCell::new(bytes))
    }
    fn load<const N: usize>(&self, address: u32) -> [u8; N] {
        self.0.borrow()[address as usize..][..N].try_into().unwrap()
    }
    fn store<const N: usize>(&self, address: u32, bytes: [u8; N]) {
        self.0.borrow_mut()[address as usize..][..N].copy_from_slice(&bytes);
    }
}

#[cfg(test)]
impl GuestMemory for Ram {
    fn read_u8(&self, a: u32) -> u8 { u8::from_be_bytes(self.load(a)) }
    fn read_u16(&self, a: u32) -> u16 { u16::from_be_bytes(self.load(a)) }
    fn read_u32(&self, a: u32) -> u32 { u32::from_be_bytes(self.load(a)) }
    fn read_u64(&self, a: u32) -> u64 { u64::from_be_bytes(self.load(a)) }
    fn write_u8(&self, a: u32, v: u8) { self.store(a, v.to_be_bytes()) }
    fn write_u16(&self, a: u32, v: u16) { self.store(a, v.to_be_bytes()) }
    fn write_u32(&self, a: u32, v: u32) { self.store(a, v.to_be_bytes()) }
    fn write_u64(&self, a: u32, v: u64) { self.store(a, v.to_be_bytes()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    thread_local!(static CALLS: RefCell<Vec<(&'static str, u64, u64)>> = const { RefCell::new(Vec::new()) });
    fn log(name: &'static str, address: u64, value: u64) {
        CALLS.with_borrow_mut(|c| c.push((name, address, value)));
    }
    extern "C" fn r8(a: u64) -> u8 { log("r8", a, 0); 1 }
    extern "C" fn r16(a: u64) -> u16 { log("r16", a, 0); 2 }
    extern "C" fn r32(a: u64) -> u32 { log("r32", a, 0); 3 }
    extern "C" fn r64(a: u64) -> u64 { log("r64", a, 0); 4 }
    extern "C" fn w8(a: u64, v: u8) { log("w8", a, v.into()) }
    extern "C" fn w16(a: u64, v: u16) { log("w16", a, v.into()) }
    extern "C" fn w32(a: u64, v: u32) { log("w32", a, v.into()) }
    extern "C" fn w64(a: u64, v: u64) { log("w64", a, v) }
    extern "C" fn sc32(a: u64, e: u32, v: u32) -> i32 { log("sc32", a, u64::from(e) << 32 | u64::from(v)); 1 }
    static OPS: MemoryOps = MemoryOps {
        read8: r8, read16: r16, read32: r32, read64: r64,
        write8: w8, write16: w16, write32: w32, write64: w64,
        store_conditional32: sc32,
    };

    const REF: u32 = 0x1_0010;
    const PUT: u32 = 0x1_0014;

    static WATCH: AtomicU32 = AtomicU32::new(0);
    static SWEEP: AtomicU32 = AtomicU32::new(0);
    static RESERVED: AtomicPtr<u8> = AtomicPtr::new(std::ptr::null_mut());
    struct Shared(StoreGuards);
    // SAFETY: it only points at atomics.
    unsafe impl Sync for Shared {}
    static GUARDS: Shared = Shared(StoreGuards { store_watch: &WATCH, null_sweep: &SWEEP, reserved_lines: &RESERVED });

    fn with_memory(test: impl FnOnce(&RuntimeMemory)) {
        // 64 direct bytes after the null page: 0x01, 0x02, ...
        let mut words = vec![0u64; (DIRECT_START as usize + 64) / 8];
        let base = words.as_mut_ptr().cast::<u8>();
        for i in 0..64 {
            unsafe { base.add(DIRECT_START as usize + i).write(i as u8 + 1) };
        }
        CALLS.with_borrow_mut(Vec::clear);
        test(&unsafe { RuntimeMemory::new(base, [64, 64], [REF, PUT], &OPS, GUARDS.0) });
    }
    fn calls() -> Vec<(&'static str, u64, u64)> {
        CALLS.with_borrow_mut(std::mem::take)
    }

    #[test]
    fn direct_reads_are_big_endian_at_any_alignment() {
        with_memory(|m| {
            assert_eq!(m.read_u8(0x1_0000), 0x01);
            assert_eq!(m.read_u16(0x1_0001), 0x0203);
            assert_eq!(m.read_u32(0x1_0004), 0x0506_0708);
            assert_eq!(m.read_u64(0x1_0003), 0x0405_0607_0809_0A0B);
            assert_eq!(m.read_u64(0x1_0038), 0x393A_3B3C_3D3E_3F40);
            assert!(calls().is_empty());
        });
    }

    #[test]
    fn special_addresses_go_through_the_runtime() {
        with_memory(|m| {
            assert_eq!(m.read_u8(0xFFFF), 1);          // null page
            assert_eq!(m.read_u16(0x1_003F), 2);       // crosses the end
            assert_eq!(m.read_u32(REF), 3);            // watched word
            assert_eq!(m.read_u64(0xFFFF_FFF8), 4);    // far past the end
            assert_eq!(calls(), [
                ("r8", 0xFFFF, 0), ("r16", 0x1_003F, 0),
                ("r32", REF.into(), 0), ("r64", 0xFFFF_FFF8, 0),
            ]);
        });
    }

    #[test]
    fn direct_writes_are_big_endian_at_any_alignment() {
        with_memory(|m| {
            m.write_u8(0x1_0000, 0xA0);
            m.write_u16(0x1_0001, 0xA1A2);
            m.write_u32(0x1_0003, 0xA3A4_A5A6);
            m.write_u64(0x1_0007, 0xA7A8_A9AA_ABAC_ADAE);
            m.write_u64(0x1_0038, 0xB0B1_B2B3_B4B5_B6B7); // up to the end
            assert!(calls().is_empty());
            assert_eq!(m.read_u64(0x1_0000), 0xA0A1_A2A3_A4A5_A6A7);
            assert_eq!(m.read_u64(0x1_0008), 0xA8A9_AAAB_ACAD_AE10);
            assert_eq!(m.read_u64(0x1_0038), 0xB0B1_B2B3_B4B5_B6B7);
        });
    }

    #[test]
    fn special_writes_go_through_the_runtime() {
        with_memory(|m| {
            m.write_u8(0xFFFF, 1);         // null page
            m.write_u16(0x1_003F, 2);      // crosses the end
            m.write_u32(PUT, 3);           // watched word
            m.write_u64(0xFFFF_FFF8, 4);   // far past the end
            assert_eq!(calls(), [
                ("w8", 0xFFFF, 1), ("w16", 0x1_003F, 2), ("w32", PUT.into(), 3), ("w64", 0xFFFF_FFF8, 4),
            ]);
            m.write_u32(REF, 5); // only reads of this one are special
            assert!(calls().is_empty());
        });
    }

    #[test]
    fn guarded_writes_go_through_the_runtime() {
        with_memory(|m| {
            let (watch, sweep) = (AtomicU32::new(0), AtomicU32::new(0));
            let mut bitmap = vec![0u8; 0x1_0000 / 1024 + 1];
            let reserved = AtomicPtr::new(bitmap.as_mut_ptr());
            let guards = StoreGuards { store_watch: &watch, null_sweep: &sweep, reserved_lines: &reserved };
            let guarded = unsafe { RuntimeMemory::new(m.base, [64, 64], [REF, PUT], &OPS, guards) };
            guarded.write_u8(0x1_0001, 9); // no line is reserved
            assert!(calls().is_empty());
            // SAFETY: the bitmap is alive and only this thread uses it.
            unsafe { reserved.load(Ordering::Relaxed).add(0x1_0000 / 1024).write(1) };
            guarded.write_u8(0x1_0001, 1);
            reserved.store(std::ptr::null_mut(), Ordering::Relaxed);
            watch.store(1, Ordering::Relaxed);
            guarded.write_u16(0x1_0002, 2);
            watch.store(0, Ordering::Relaxed);
            sweep.store(1, Ordering::Relaxed);
            guarded.write_u32(0x1_0004, 3);
            assert_eq!(calls(), [("w8", 0x1_0001, 1), ("w16", 0x1_0002, 2), ("w32", 0x1_0004, 3)]);
        });
    }

    #[test]
    fn a_zero_span_turns_direct_access_off() {
        with_memory(|m| {
            let off = unsafe { RuntimeMemory::new(m.base, [0, 0], [REF, PUT], &OPS, GUARDS.0) };
            assert_eq!(off.read_u8(0x1_0000), 1);
            off.write_u64(0x1_0008, 4);
            assert_eq!(calls(), [("r8", 0x1_0000, 0), ("w64", 0x1_0008, 4)]);
        });
    }

    #[test]
    fn a_conditional_store_goes_through_the_runtime() {
        with_memory(|m| {
            assert!(m.store_conditional_u32(0x1_0004, 7, 8));
            assert_eq!(calls(), [("sc32", 0x1_0004, 7 << 32 | 8)]);
        });
    }

    #[test]
    fn a_descriptor_call_switches_r2_and_back() {
        /// Notes CTR, r2 and r3 at the call, and leaves garbage in r2.
        struct Callee(RefCell<Vec<[u64; 3]>>);
        impl GuestCalls for Callee {
            fn indirect(&self, c: &mut PpuContext) {
                self.0.borrow_mut().push([c.ctr, c.gpr[2], c.gpr[3]]);
                (c.gpr[2], c.gpr[3]) = (0xBAD, 5);
            }
            fn direct(&self, _: &mut PpuContext, _: u32) { unreachable!() }
            fn original(&self, _: &mut PpuContext, _: u32) { unreachable!() }
        }
        let memory = Ram::new(vec![0; 0x100]);
        memory.write_u32(0x40, 0x3000_1000);
        memory.write_u32(0x44, 0x3000_2000);
        let callee = Callee(RefCell::default());
        let mut c = PpuContext::default();
        (c.gpr[1], c.gpr[2], c.gpr[3]) = (0x80, 0x3000_3000, 4);
        call_descriptor(&mut c, &memory, &callee, 0x40);
        assert_eq!(callee.0.take(), [[0x3000_1000, 0x3000_2000, 4]]);
        assert_eq!((c.gpr[2], c.gpr[3]), (0x3000_3000, 5));
        assert_eq!(memory.read_u64(0xA8), 0x3000_3000);
    }

    #[test]
    fn cr7_is_the_lowest_nibble() {
        let mut c = PpuContext { cr: 0x1234_5678, xer: 0x8000_0000, ..Default::default() };
        c.set_cr_field(7, std::cmp::Ordering::Greater);
        assert_eq!(c.cr, 0x1234_5675);
        c.xer = 0x7FFF_FFFF;
        c.set_cr_field(7, std::cmp::Ordering::Less);
        assert_eq!(c.cr, 0x1234_5678);
    }

    #[test]
    fn cr0_keeps_the_other_fields_and_copies_summary_overflow() {
        let mut c = PpuContext { cr: 0x1234_5678, xer: 0x8000_0000, ..Default::default() };
        c.set_cr0(std::cmp::Ordering::Less);
        assert_eq!(c.cr, 0x9234_5678);
        c.xer = 0;
        c.set_cr0(std::cmp::Ordering::Equal);
        assert_eq!(c.cr, 0x2234_5678);
    }
}
