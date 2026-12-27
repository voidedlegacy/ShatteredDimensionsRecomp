//! How code here calls the engine and the rest of the game: with a stack frame
//! like the original's, and arguments in registers.
//!
//! Whatever is called can change any state, or call the function that is calling
//! before it returns. So state stays in guest memory, and is read again after
//! every call.

use crate::gamelogic::{read_single, write_single};
use crate::guest::{GuestCalls, GuestMemory, PpuContext, call_descriptor};

/// A function's address and the size of its stack frame.
pub type Frame = (u32, u32);
/// An engine function: the pointer to its table, and its place in there.
pub type Engine = (u32, u32);

/// No object.
pub const NO_HANDLE: u32 = 0xFFFF_FFFF;
/// The object that is running, whichever that is.
pub const SELF: u32 = 0x8000_0001;
/// Where the hero's handle is.
const HERO: u32 = 0x30A2_AF54;
/// (handle, selector) -> a handle.
const RESOLVE: Engine = (0x30AA_515C, 0x04);

/// One call of a replacement that calls guest code itself.
pub struct Caller<'a, M, G> {
    /// The registers.
    pub c: &'a mut PpuContext,
    /// The game's memory.
    pub memory: &'a M,
    /// The way out.
    pub calls: &'a G,
    /// Where calls say they come from. Nothing returns there.
    link: u32,
}

impl<'a, M: GuestMemory, G: GuestCalls> Caller<'a, M, G> {
    /// Starts one. [`Self::framed`] has to be around whatever it calls.
    pub fn new(c: &'a mut PpuContext, memory: &'a M, calls: &'a G) -> Self {
        Self { c, memory, calls, link: 0 }
    }

    /// Reads a word.
    pub fn read(&self, address: u32) -> u32 {
        self.memory.read_u32(address)
    }
    /// Reads a byte.
    pub fn read_u8(&self, address: u32) -> u8 {
        self.memory.read_u8(address)
    }
    /// Reads a single.
    pub fn single(&self, address: u32) -> f64 {
        read_single(self.memory, address)
    }
    /// Writes a word.
    pub fn write(&self, address: u32, value: u32) {
        self.memory.write_u32(address, value);
    }
    /// Writes a byte.
    pub fn write_u8(&self, address: u32, value: u8) {
        self.memory.write_u8(address, value);
    }
    /// Writes a single.
    pub fn set(&self, address: u32, value: f64) {
        write_single(self.memory, address, value);
    }

    /// Runs `body` in a stack frame like the original's. The registers a caller
    /// counts on come back whatever the callees did.
    pub fn framed<R>(&mut self, (function, size): Frame, body: impl FnOnce(&mut Self) -> R) -> R {
        let (stack, link) = (self.c.gpr[1], self.c.lr);
        let (mut kept, mut kept_floats) = ([0; 18], [0.0; 18]);
        kept.copy_from_slice(&self.c.gpr[14..]);
        kept_floats.copy_from_slice(&self.c.fpr[14..]);
        self.memory.write_u64((stack as u32).wrapping_add(0x10), link);
        self.c.gpr[1] = stack.wrapping_sub(size.into());
        self.memory.write_u64(self.c.gpr[1] as u32, stack);
        let caller = std::mem::replace(&mut self.link, function);
        let result = body(self);
        self.link = caller;
        self.c.gpr[14..].copy_from_slice(&kept);
        self.c.fpr[14..].copy_from_slice(&kept_floats);
        (self.c.gpr[1], self.c.lr) = (stack, link);
        result
    }

    /// The address `offset` bytes up in the frame. The first 0x70 are the callees'.
    pub fn local(&self, offset: u32) -> u32 {
        (self.c.gpr[1] as u32).wrapping_add(offset)
    }
    /// Clears words in the frame, for a callee to write to. Returns where.
    pub fn cleared(&self, offset: u32, words: u32) -> u32 {
        let local = self.local(offset);
        (0..words).for_each(|i| self.write(local.wrapping_add(4 * i), 0));
        local
    }

    /// Sets f1 and those after it, for the next call.
    pub fn with<const N: usize>(&mut self, singles: [f64; N]) -> &mut Self {
        self.c.fpr[1..=N].copy_from_slice(&singles);
        self
    }
    fn arguments<const N: usize>(&mut self, arguments: [u32; N]) {
        for (register, argument) in self.c.gpr[3..].iter_mut().zip(arguments) {
            *register = argument.into();
        }
        self.c.lr = self.link.into();
    }

    /// What an engine function's table has for it now.
    pub fn descriptor(&self, (table, slot): Engine) -> u32 {
        self.read(self.read(table).wrapping_add(slot))
    }
    /// Calls a descriptor. Returns r3. A single comes back in [`Self::result`].
    pub fn call_descriptor<const N: usize>(&mut self, descriptor: u32, arguments: [u32; N]) -> u32 {
        self.arguments(arguments);
        call_descriptor(self.c, self.memory, self.calls, descriptor);
        self.c.gpr[3] as u32
    }
    /// The same with whole registers, for arguments that are signed.
    pub fn call_descriptor_wide<const N: usize>(&mut self, descriptor: u32, arguments: [u64; N]) -> u32 {
        self.c.gpr[3..3 + N].copy_from_slice(&arguments);
        self.c.lr = self.link.into();
        call_descriptor(self.c, self.memory, self.calls, descriptor);
        self.c.gpr[3] as u32
    }
    /// Calls an engine function. It is looked up for every call: the cheats put
    /// themselves around some of them.
    pub fn call<const N: usize>(&mut self, function: Engine, arguments: [u32; N]) -> u32 {
        self.call_descriptor(self.descriptor(function), arguments)
    }
    /// Calls a method of `object`, which is also the first argument.
    pub fn call_method<const N: usize>(&mut self, object: u32, slot: u32, arguments: [u32; N]) -> u32 {
        let descriptor = self.read(self.read(object).wrapping_add(slot));
        self.c.gpr[3] = object.into();
        for (register, argument) in self.c.gpr[4..].iter_mut().zip(arguments) {
            *register = argument.into();
        }
        self.c.lr = self.link.into();
        call_descriptor(self.c, self.memory, self.calls, descriptor);
        self.c.gpr[3] as u32
    }
    /// Calls a function of the same module, which no hook sees.
    pub fn call_module<const N: usize>(&mut self, function: u32, arguments: [u32; N]) -> u32 {
        self.arguments(arguments);
        self.calls.direct(self.c, function);
        self.c.gpr[3] as u32
    }
    /// [`Self::call_module`] with whole registers, for arguments that are signed.
    pub fn call_module_wide<const N: usize>(&mut self, function: u32, arguments: [u64; N]) -> u32 {
        self.c.gpr[3..3 + N].copy_from_slice(&arguments);
        self.call_module_as_is(function)
    }
    /// The same, with the arguments in their registers already.
    pub fn call_module_as_is(&mut self, function: u32) -> u32 {
        self.c.lr = self.link.into();
        self.calls.direct(self.c, function);
        self.c.gpr[3] as u32
    }

    /// The handle of the object that is running.
    pub fn own_handle(&mut self) -> u32 {
        self.call(RESOLVE, [SELF, 0])
    }
    /// The hero's handle. One that is out of date is forgotten.
    pub fn resolve_hero(&mut self) -> u32 {
        let hero = self.read(HERO);
        if hero != NO_HANDLE {
            let resolved = self.call(RESOLVE, [hero, 0]);
            if self.read(HERO) != resolved {
                self.write(HERO, NO_HANDLE);
            }
        }
        self.read(HERO)
    }

    /// The number the last call returned.
    pub fn result(&self) -> f64 {
        self.c.fpr[1]
    }
}
