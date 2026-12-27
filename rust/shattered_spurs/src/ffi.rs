//! The C interface: `include/shattered_spurs.h`.
#![allow(unsafe_code)]

use crate::guest::stage::{self, Empty};
use crate::guest::{Direct, Guest};
use crate::host::{Descriptor, Host, Line, Mailboxes};
use crate::job_84ab28ab::run;
use crate::local_store::{LocalStore, SIZE};
use crate::transfer::{Backend, Entry, Error, Options, Refused, Transfer, Transfers};
use crate::{
    job_106d6dd6, job_16900ed7, job_1744c81f, job_2fed1caa, job_491c48d0, job_52340253, job_659a236b, job_8ba47f48, job_9811847f,
    job_1ed5b24d, job_4928f3bb, job_989f9a66, job_9fde3ad8, job_be9f0b01, job_f65b77dd, job_fd5b897d,
};
use std::cell::RefCell;
use std::ffi::c_void;

/// `shattered_spurs_dma`: the port's way to do transfers.
#[derive(Clone, Copy)]
#[repr(C)]
#[allow(missing_docs)]
pub struct Callbacks {
    pub user: *mut c_void,
    pub transfer: Option<unsafe extern "C" fn(*mut c_void, *mut u8, *const Transfer) -> i32>,
    pub ordered_put: Option<unsafe extern "C" fn(*mut c_void, *mut u8, *const Transfer) -> i32>,
    pub wait: Option<unsafe extern "C" fn(*mut c_void, u32)>,
    pub acknowledge_stall: Option<unsafe extern "C" fn(*mut c_void, u32)>,
    pub ring_full: Option<unsafe extern "C" fn(*mut c_void, u32)>,
}

/// Transfers through callbacks.
struct Called {
    callbacks: Callbacks,
    transfer: unsafe extern "C" fn(*mut c_void, *mut u8, *const Transfer) -> i32,
}

impl Transfers for Called {
    fn transfer(&mut self, ls: &mut LocalStore, t: Transfer) -> Result<(), Refused> {
        // SAFETY: the caller of the entry function vouches for the callbacks;
        // both pointers are valid during the call, and nothing else uses `ls`.
        let result = unsafe { (self.transfer)(self.callbacks.user, ls.0.as_mut_ptr(), &t) };
        if result == 0 { Ok(()) } else { Err(Refused) }
    }
    fn publish(&mut self, ls: &mut LocalStore, t: Transfer) -> Result<(), Refused> {
        let put = self.callbacks.ordered_put.unwrap_or(self.transfer);
        // SAFETY: as above.
        let result = unsafe { put(self.callbacks.user, ls.0.as_mut_ptr(), &t) };
        if result == 0 { Ok(()) } else { Err(Refused) }
    }
    fn wait(&mut self, tags: u32) {
        if let Some(wait) = self.callbacks.wait {
            // SAFETY: as above.
            unsafe { wait(self.callbacks.user, tags) }
        }
    }
    fn acknowledge_stall(&mut self, tag: u32) {
        if let Some(acknowledge) = self.callbacks.acknowledge_stall {
            // SAFETY: as above.
            unsafe { acknowledge(self.callbacks.user, tag) }
        }
    }
    fn ring_is_full(&mut self, reads: u32) {
        match self.callbacks.ring_full {
            // SAFETY: as above.
            Some(full) => unsafe { full(self.callbacks.user, reads) },
            None => std::thread::yield_now(),
        }
    }
}

/// # Safety
/// `callbacks` is null or points to callbacks that can be called.
unsafe fn called(callbacks: *const Callbacks) -> Option<Called> {
    // SAFETY: by the condition above.
    let callbacks = *unsafe { callbacks.as_ref() }?;
    Some(Called { callbacks, transfer: callbacks.transfer? })
}

fn code(result: Result<impl Sized, Error>) -> i32 {
    result.map_or_else(|error| error as i32, |_| 0)
}

thread_local! {
    /// The local store of the jobs of this thread.
    static STORE: RefCell<Box<[u8; SIZE]>> =
        RefCell::new(vec![0; SIZE].into_boxed_slice().try_into().expect("the size is right"));
}

/// Runs the job whose descriptor is at `job_ea`. See the header.
///
/// # Safety
/// `vm_base` must be aligned to 128 and valid for `vm_size` bytes, used by other
/// threads only as [`Guest::new`] says. `dma` is null, or its callbacks can be
/// called from this thread and do not come back into this library.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_spurs_run_84ab28ab(
    vm_base: *mut u8, vm_size: u64, job_ea: u32, job_size: u32, spu_number: u32, dma: *const Callbacks, float_rz: bool,
) -> i32 {
    if vm_base.is_null() || vm_base as usize % 128 != 0 {
        return Error::BadDescriptor as i32;
    }
    // SAFETY: by the conditions of this function.
    let (guest, called) = unsafe { (Guest::new(vm_base, vm_size), called(dma)) };
    let options = Options { float_rz, ..Options::default() };
    STORE.with_borrow_mut(|store| {
        let ls = &mut LocalStore(store);
        code(stage::stage(ls, &guest, job_ea, job_size, spu_number, Empty::Refused).and_then(|entry| match called {
            Some(mut called) => run(ls, entry, &mut called, options),
            None => run(ls, entry, &mut Direct(guest), options),
        }))
    })
}

/// Runs the job that the caller has set up in a local store. See the header.
///
/// # Safety
/// `ls` must be valid for 256 KB that nothing else uses, but for the callbacks
/// during a call. The callbacks can be called from this thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_spurs_run_84ab28ab_staged(
    ls: *mut u8, context: u32, descriptor: u32, stack: u32, dma: *const Callbacks, float_rz: bool,
) -> i32 {
    // SAFETY: by the conditions of this function.
    let (Some(store), Some(mut called)) = (unsafe { ls.cast::<[u8; SIZE]>().as_mut() }, unsafe { called(dma) }) else {
        return Error::BadDescriptor as i32;
    };
    let options = Options { float_rz, ..Options::default() };
    code(run(&mut LocalStore(store), Entry { context, descriptor, stack }, &mut called, options))
}

// ---- all jobs ----

/// `shattered_spurs_job`: one job to run.
#[derive(Clone, Copy)]
#[repr(C)]
#[allow(missing_docs)]
pub struct Job {
    pub vm_base: *mut u8,
    pub vm_size: u64,
    pub job_ea: u32,
    pub job_size: u32,
    pub spu_number: u32,
    pub spurs_ea: u32,
    pub float_rz: bool,
}

/// `shattered_spurs_host`: everything that is the port's.
#[derive(Clone, Copy)]
#[repr(C)]
#[allow(missing_docs)]
pub struct HostCallbacks {
    pub dma: Callbacks,
    pub get_line: Option<unsafe extern "C" fn(*mut c_void, u32, *mut u8) -> i32>,
    pub put_line_conditional: Option<unsafe extern "C" fn(*mut c_void, u32, *const u8) -> i32>,
    pub in_mbox_count: Option<unsafe extern "C" fn(*mut c_void) -> u32>,
    pub out_mbox: Option<unsafe extern "C" fn(*mut c_void, u32)>,
    pub out_intr_mbox: Option<unsafe extern "C" fn(*mut c_void, u32)>,
    pub in_mbox: Option<unsafe extern "C" fn(*mut c_void) -> u32>,
}

/// The port's functions, and guest memory for what it leaves out.
struct Port {
    direct: Direct,
    called: Option<Called>,
    lines: Option<Lines>,
    mailboxes: Option<CalledMailboxes>,
}
struct Lines {
    user: *mut c_void,
    get: unsafe extern "C" fn(*mut c_void, u32, *mut u8) -> i32,
    put: unsafe extern "C" fn(*mut c_void, u32, *const u8) -> i32,
}
struct CalledMailboxes {
    user: *mut c_void,
    waiting: unsafe extern "C" fn(*mut c_void) -> u32,
    send: unsafe extern "C" fn(*mut c_void, u32),
    interrupt: unsafe extern "C" fn(*mut c_void, u32),
    receive: unsafe extern "C" fn(*mut c_void) -> u32,
}

impl Port {
    /// `None` if there is only one of the two functions for lines, or only some of
    /// those for mailboxes.
    ///
    /// # Safety
    /// `host` is null, or its callbacks can be called.
    unsafe fn new(guest: Guest, host: *const HostCallbacks) -> Option<Self> {
        // SAFETY: by the condition above.
        let Some(host) = (unsafe { host.as_ref() }) else {
            return Some(Self { direct: Direct(guest), called: None, lines: None, mailboxes: None });
        };
        let user = host.dma.user;
        let lines = match (host.get_line, host.put_line_conditional) {
            (Some(get), Some(put)) => Some(Lines { user, get, put }),
            (None, None) => None,
            _ => return None,
        };
        let mailboxes = match (host.in_mbox_count, host.out_mbox, host.out_intr_mbox, host.in_mbox) {
            (Some(waiting), Some(send), Some(interrupt), Some(receive)) => {
                Some(CalledMailboxes { user, waiting, send, interrupt, receive })
            }
            (None, None, None, None) => None,
            _ => return None,
        };
        // SAFETY: as above.
        let called = unsafe { called(&host.dma) };
        Some(Self { direct: Direct(guest), called, lines, mailboxes })
    }
}

impl Transfers for Port {
    fn transfer(&mut self, ls: &mut LocalStore, t: Transfer) -> Result<(), Refused> {
        match &mut self.called {
            Some(called) => called.transfer(ls, t),
            None => self.direct.transfer(ls, t),
        }
    }
    fn publish(&mut self, ls: &mut LocalStore, t: Transfer) -> Result<(), Refused> {
        match &mut self.called {
            Some(called) => called.publish(ls, t),
            None => self.direct.publish(ls, t),
        }
    }
    fn wait(&mut self, tags: u32) {
        if let Some(called) = &mut self.called {
            called.wait(tags);
        }
    }
    fn acknowledge_stall(&mut self, tag: u32) {
        if let Some(called) = &mut self.called {
            called.acknowledge_stall(tag);
        }
    }
    fn ring_is_full(&mut self, reads: u32) {
        match &mut self.called {
            Some(called) => called.ring_is_full(reads),
            None => self.direct.ring_is_full(reads),
        }
    }
}
impl Host for Port {
    fn peek(&self, address: u32, to: &mut [u8]) -> Option<()> {
        self.direct.peek(address, to)
    }
    fn get_line(&mut self, address: u32) -> Result<Line, Refused> {
        let Some(lines) = &self.lines else { return self.direct.get_line(address) };
        let mut line = Line([0; 128]);
        // SAFETY: the caller vouches for the callbacks; the line has 128 bytes.
        let result = unsafe { (lines.get)(lines.user, address & !127, line.0.as_mut_ptr()) };
        if result == 0 { Ok(line) } else { Err(Refused) }
    }
    fn put_line(&mut self, address: u32, before: &Line, after: &Line) -> Result<bool, Refused> {
        let Some(lines) = &self.lines else { return self.direct.put_line(address, before, after) };
        // SAFETY: as above.
        match unsafe { (lines.put)(lines.user, address & !127, after.0.as_ptr()) } {
            0 => Ok(true),
            1 => Ok(false),
            _ => Err(Refused),
        }
    }
    fn mailboxes(&mut self) -> Option<&mut dyn Mailboxes> {
        self.mailboxes.as_mut().map(|mailboxes| mailboxes as _)
    }
}
// SAFETY of the four: the caller vouches for the callbacks.
impl Mailboxes for CalledMailboxes {
    fn waiting(&mut self) -> u32 {
        unsafe { (self.waiting)(self.user) }
    }
    fn send(&mut self, value: u32) {
        unsafe { (self.send)(self.user, value) }
    }
    fn interrupt(&mut self, value: u32) {
        unsafe { (self.interrupt)(self.user, value) }
    }
    fn receive(&mut self) -> u32 {
        unsafe { (self.receive)(self.user) }
    }
}

/// A job with its memory and the port around it.
struct Call {
    job: Job,
    guest: Guest,
    port: Port,
}

impl Call {
    /// # Safety
    /// As for the functions below.
    unsafe fn new(job: *const Job, host: *const HostCallbacks) -> Result<Self, Error> {
        // SAFETY: null, or a job.
        let job = *unsafe { job.as_ref() }.ok_or(Error::BadDescriptor)?;
        if job.vm_base.is_null() || job.vm_base as usize % 128 != 0 {
            return Err(Error::BadDescriptor);
        }
        // SAFETY: by the condition of this function.
        let (guest, port) = unsafe {
            let guest = Guest::new(job.vm_base, job.vm_size);
            (guest, Port::new(guest, host).ok_or(Error::NeedsHost)?)
        };
        Ok(Self { job, guest, port })
    }
    fn descriptor(&self) -> Result<Descriptor, Error> {
        Descriptor::read(&self.guest, self.job.job_ea, self.job.job_size)
    }
    /// Sets the job up in the local store of this thread, and runs `f` on it.
    fn staged<R>(&mut self, f: impl FnOnce(&mut LocalStore, Entry, &mut Port) -> Result<R, Error>) -> Result<(), Error> {
        self.staged_with(Empty::Refused, f)
    }
    /// The same for a job that has inputs without a byte: a pose without floats, say.
    fn staged_with<R>(
        &mut self, empty: Empty, f: impl FnOnce(&mut LocalStore, Entry, &mut Port) -> Result<R, Error>,
    ) -> Result<(), Error> {
        let Job { job_ea, job_size, spu_number, .. } = self.job;
        STORE.with_borrow_mut(|store| {
            let ls = &mut LocalStore(store);
            let entry = stage::stage(ls, &self.guest, job_ea, job_size, spu_number, empty)?;
            f(ls, entry, &mut self.port).map(|_| ())
        })
    }

    fn run_84ab28ab(&mut self) -> Result<(), Error> {
        let options = Options { float_rz: self.job.float_rz, ..Options::default() };
        self.staged(|ls, entry, port| run(ls, entry, port, options))
    }
    fn run_8ba47f48(&mut self) -> Result<(), Error> {
        job_8ba47f48::run(&self.descriptor()?, &mut self.port).map(|_| ())
    }
    fn run_1744c81f(&mut self) -> Result<(), Error> {
        job_1744c81f::run(&self.descriptor()?, &mut self.port).map(|_| ())
    }
    fn run_659a236b(&mut self) -> Result<(), Error> {
        job_659a236b::run(&self.descriptor()?, self.job.spurs_ea, &mut self.port).map(|_| ())
    }
    fn run_491c48d0(&mut self) -> Result<(), Error> {
        if self.port.called.is_none() {
            return job_491c48d0::copy_directly(&self.descriptor()?, &self.guest);
        }
        self.staged(job_491c48d0::run)
    }
    fn run_f65b77dd(&mut self) -> Result<(), Error> {
        self.staged(|ls, entry, port| job_f65b77dd::run(ls, entry, port, false))
    }
    fn run_2fed1caa(&mut self) -> Result<(), Error> {
        let float_rz = self.job.float_rz;
        self.staged(|ls, entry, port| job_2fed1caa::run(ls, entry, port, Backend::Neon, float_rz))
    }
    fn run_106d6dd6(&mut self) -> Result<(), Error> {
        if self.port.called.is_none() {
            return job_106d6dd6::run_directly(&self.descriptor()?, &self.guest);
        }
        self.staged(job_106d6dd6::run)
    }
    fn run_52340253(&mut self) -> Result<(), Error> {
        let float_rz = self.job.float_rz;
        self.staged(|ls, entry, port| job_52340253::run(ls, entry, port, Backend::Neon, float_rz))
    }
    fn run_16900ed7(&mut self) -> Result<(), Error> {
        let float_rz = self.job.float_rz;
        self.staged(|ls, entry, port| job_16900ed7::run(ls, entry, port, Backend::Neon, float_rz))
    }
    fn run_989f9a66(&mut self) -> Result<(), Error> {
        let float_rz = self.job.float_rz;
        self.staged(|ls, entry, port| job_989f9a66::run(ls, entry, port, Backend::Neon, float_rz))
    }
    fn run_9811847f(&mut self) -> Result<(), Error> {
        let float_rz = self.job.float_rz;
        self.staged(|ls, entry, port| job_9811847f::run(ls, entry, port, Backend::Neon, float_rz))
    }
    fn run_fd5b897d(&mut self) -> Result<(), Error> {
        let float_rz = self.job.float_rz;
        self.staged(|ls, entry, port| job_fd5b897d::run(ls, entry, port, Backend::Neon, float_rz))
    }
    fn run_1ed5b24d(&mut self) -> Result<(), Error> {
        let float_rz = self.job.float_rz;
        self.staged(|ls, entry, port| job_1ed5b24d::run(ls, entry, port, Backend::Neon, float_rz))
    }
    fn run_4928f3bb(&mut self) -> Result<(), Error> {
        let float_rz = self.job.float_rz;
        self.staged_with(Empty::Skipped, |ls, entry, port| job_4928f3bb::run(ls, entry, port, Backend::Neon, float_rz))
    }
    fn run_be9f0b01(&mut self) -> Result<(), Error> {
        let float_rz = self.job.float_rz;
        self.staged_with(Empty::Skipped, |ls, entry, port| job_be9f0b01::run(ls, entry, port, Backend::Neon, float_rz))
    }
    fn run_9fde3ad8(&mut self) -> Result<(), Error> {
        let float_rz = self.job.float_rz;
        self.staged_with(Empty::Skipped, |ls, entry, port| job_9fde3ad8::run(ls, entry, port, Backend::Neon, float_rz))
    }
}

macro_rules! jobs {
    ($($hash:literal $name:ident $run:ident;)*) => {
        $(
            /// Runs one job of this kind. See the header.
            ///
            /// # Safety
            /// `job` is null or points to a job, and `host` is null or points to a
            /// host. The job's `vm_base` is valid for `vm_size` bytes, used by other
            /// threads only as [`Guest::new`] says. The callbacks can be called from
            /// this thread and do not come back into this library.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn $name(job: *const Job, host: *const HostCallbacks) -> i32 {
                // SAFETY: by the conditions of this function.
                code(unsafe { Call::new(job, host) }.and_then(|mut call| call.$run()))
            }
        )*
        /// The programs that this library has, by their hashes.
        pub const JOBS: &[u64] = &[$($hash,)*];
        fn run_by_hash(hash: u64, call: &mut Call) -> Option<Result<(), Error>> {
            match hash {
                $($hash => Some(call.$run()),)*
                _ => None,
            }
        }
    };
}
jobs! {
    0x8BA4_7F48_4E13_2159 shattered_spurs_run_8ba47f48 run_8ba47f48;
    0x1744_C81F_428B_DBC3 shattered_spurs_run_1744c81f run_1744c81f;
    0x659A_236B_CFC5_90AA shattered_spurs_run_659a236b run_659a236b;
    0x491C_48D0_7270_C793 shattered_spurs_run_491c48d0 run_491c48d0;
    0xF65B_77DD_2E07_DE88 shattered_spurs_run_f65b77dd run_f65b77dd;
    0x2FED_1CAA_52E7_242F shattered_spurs_run_2fed1caa run_2fed1caa;
    0x84AB_28AB_EF1E_4A21 shattered_spurs_run_mesh run_84ab28ab;
    0x106D_6DD6_8BC0_2B5F shattered_spurs_run_106d6dd6 run_106d6dd6;
    0x5234_0253_49DF_0019 shattered_spurs_run_52340253 run_52340253;
    0x1690_0ED7_1ADE_E8FB shattered_spurs_run_16900ed7 run_16900ed7;
    0x989F_9A66_95EF_5333 shattered_spurs_run_989f9a66 run_989f9a66;
    0x9811_847F_86E7_6455 shattered_spurs_run_9811847f run_9811847f;
    0xFD5B_897D_86EC_5628 shattered_spurs_run_fd5b897d run_fd5b897d;
    0x1ED5_B24D_FAC0_08C2 shattered_spurs_run_1ed5b24d run_1ed5b24d;
    0x4928_F3BB_DBAC_320E shattered_spurs_run_4928f3bb run_4928f3bb;
    0xBE9F_0B01_B96E_74CD shattered_spurs_run_be9f0b01 run_be9f0b01;
    0x9FDE_3AD8_DBE5_FF8C shattered_spurs_run_9fde3ad8 run_9fde3ad8;
}

/// Runs a job if this library has its program and can run it: then 1, else 0, and
/// nothing outside has changed. See the header.
///
/// # Safety
/// As for the functions above. `result` is null, or can be written to.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_spurs_try_run(
    job_hash: u64, job: *const Job, host: *const HostCallbacks, result: *mut i32,
) -> i32 {
    let ended = if JOBS.contains(&job_hash) {
        // SAFETY: by the conditions of this function.
        unsafe { Call::new(job, host) }.and_then(|mut call| run_by_hash(job_hash, &mut call).unwrap_or(Err(Error::UnknownJob)))
    } else {
        Err(Error::UnknownJob)
    };
    // SAFETY: null, or can be written to.
    if let Some(result) = unsafe { result.as_mut() } {
        *result = code(ended);
    }
    i32::from(ended.map_or_else(|error| !error.is_clean(), |()| true))
}
