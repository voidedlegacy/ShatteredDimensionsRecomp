//! The two adapters between [`RenderBackend`] and the C interface
//! `rsx_draw_backend` (`rsx_draw_engine.h` with `patches/ps3recomp.patch`).
//!
//! - [`CBackendAdapter`]: Rust draws through a C backend.
//! - [`export_rsx_draw_backend`]: the C engine draws through a Rust backend.
//! - [`ExportedBackend::passthrough`]: both in a row, step R0.
//!
//! Rules kept here:
//! 1. A callback whose [`Caps`] flag is off is NULL, never a function that
//!    returns 0.
//! 2. `bind_*` and `set_*` calls are collected and sent as one packet at `draw`.
//! 3. No panic crosses into C. It is caught, logged once, and the call has no
//!    effect. In a build with `panic = "abort"` the program ends instead.
//!
//! What a round trip normalises, because the trait cannot say it: the value of a
//! part that `clear_depth_stencil` does not clear (its flag is off) arrives as
//! 0, and `seed_row_bytes` without a seed arrives as 0.

use crate::render::*;
use core::ffi::{CStr, c_char, c_int, c_void};
use core::mem::{offset_of, size_of};
use core::ptr::{self, NonNull};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

const CLEAR_DEPTH: u32 = 1;
const CLEAR_STENCIL: u32 = 2;

// `=` marks the place of `texture_upload_ordered`, the one field that is not a
// callback.
macro_rules! c_table {
    ($($a:ident($($at:ty),*) $(-> $ar:ty)?;)* = $($b:ident($($bt:ty),*) $(-> $br:ty)?;)* = $($d:ident($($dt:ty),*) $(-> $dr:ty)?;)*) => {
        /// `rsx_draw_backend`, in C order. Field meanings are in
        /// `rsx_draw_engine.h`.
        #[derive(Clone, Copy)]
        #[repr(C)]
        #[allow(missing_docs)]
        pub struct RsxDrawBackend {
            pub user: *mut c_void,
            $(pub $a: Option<unsafe extern "C" fn(*mut c_void $(, $at)*) $(-> $ar)?>,)*
            pub texture_upload_ordered: c_int,
            $(pub $b: Option<unsafe extern "C" fn(*mut c_void $(, $bt)*) $(-> $br)?>,)*
            $(pub $d: Option<unsafe extern "C" fn(*mut c_void $(, $dt)*) $(-> $dr)?>,)*
        }

        impl RsxDrawBackend {
            /// A table without a single callback.
            pub const EMPTY: Self = Self {
                user: ptr::null_mut(),
                $($a: None,)*
                texture_upload_ordered: 0,
                $($b: None,)*
                $($d: None,)*
            };

            /// The 41 callbacks that draw a picture, in C order, and whether each one
            /// is there. The last five only make it faster or describe it.
            pub fn callbacks(&self) -> Vec<(&'static str, bool)> {
                vec![$((stringify!($a), self.$a.is_some()),)* $((stringify!($b), self.$b.is_some()),)*]
            }
            /// Byte offset of every field in C order, for layout checks.
            pub fn offsets() -> Vec<(&'static str, usize)> {
                vec![
                    ("user", offset_of!(Self, user)),
                    $((stringify!($a), offset_of!(Self, $a)),)*
                    ("texture_upload_ordered", offset_of!(Self, texture_upload_ordered)),
                    $((stringify!($b), offset_of!(Self, $b)),)*
                    $((stringify!($d), offset_of!(Self, $d)),)*
                ]
            }
            /// Name, argument types and result of all 46 callbacks, as Rust
            /// spells them, for checks against the C header.
            pub fn signatures() -> Vec<(&'static str, Vec<&'static str>, &'static str)> {
                vec![
                    $((stringify!($a), vec![$(stringify!($at)),*], concat!($(stringify!($ar))?)),)*
                    $((stringify!($b), vec![$(stringify!($bt)),*], concat!($(stringify!($br))?)),)*
                    $((stringify!($d), vec![$(stringify!($dt)),*], concat!($(stringify!($dr))?)),)*
                ]
            }
            /// Clears every callback that `other` does not have.
            fn drop_missing(&mut self, other: &Self) {
                $(if other.$a.is_none() { self.$a = None; })*
                $(if other.$b.is_none() { self.$b = None; })*
                $(if other.$d.is_none() { self.$d = None; })*
            }
        }
    };
}

c_table! {
    init(u32, u32) -> c_int;
    shutdown();
    submit_and_wait(u32);
    texture_create(u32, u32, u32, u32, u32, u32, u32) -> u32;
    texture_upload(u32, u32, u32, u32, u32, *const c_void, u32, u32);
    texture_release(u32);
    color_target_create(u32, u32, u32, *const c_void, u32) -> u32;
    color_target_release(u32);
    color_target_write(u32, u32, u32, u32, u32, *const c_void, u32);
    surface_view(u32, u32, u32) -> u32;
    depth_target_create(u32, u32) -> u32;
    depth_target_release(u32);
    depth_snapshot(u32, u32, u32) -> u32;
    pipeline_create(*const c_char, *const c_char, *const RenderState, *const VertexLayout, u32, u32, u32) -> u32;
    pipeline_release(u32);
    bind_targets(*const u32, u32, u32);
    bind_pipeline(u32);
    bind_vs_constants(*const c_void, u32);
    bind_ps_constants(*const c_void, u32);
    bind_textures(*const u32, *const Sampler, u32);
    bind_vertex_textures(*const u32, *const Sampler, u32);
    set_viewport(f32, f32, f32, f32);
    set_scissor(u32, u32, u32, u32);
    set_stencil_ref(u32);
    set_depth_bounds(f32, f32);
    set_blend_color(*const f32);
    set_depth_bias(f32, f32, u32);
    draw(u32, *const c_void, u32, u32, *const u32, u32);
    clear_color(u32, *const f32);
    clear_depth_stencil(u32, u32, f32, u8);
    present(u32);
    readback(u32, u32, u32, u32, u32, *mut c_void, u32);
    depth_readback(u32, u32, u32, u32, u32, *mut f32, u32) -> c_int;
    color_snapshot(u32) -> u32;
    texture_create_3d(u32, u32, u32, u32, u32, u32, u32) -> u32;
    texture_upload_3d(u32, u32, u32, u32, u32, *const c_void, u32);
    =
    depth_as_color(u32, u32, u32, u32) -> u32;
    depth_pair_as_color(u32, u32, u32, u32, u32, u32) -> u32;
    clear_color_rect(u32, *const f32, u32, u32, u32, u32);
    clear_depth_stencil_rect(u32, u32, f32, u8, u32, u32, u32, u32);
    depth_snapshot_into(u32, u32) -> u32;
    =
    draw_reserve(u32, u32, *mut *mut u8, *mut *mut u16) -> c_int;
    draw_reserved(u32, u32, u32);
    bind_vs_constant_rows(*const c_void, u32, *const u64);
    render_scale2() -> u32;
    depth_tail_as_color(u32, u32, u32, u32, u32, u32) -> u32;
}

impl RsxDrawBackend {
    /// The flags that match this table. A pair counts only when both are there.
    pub fn caps(&self) -> Caps {
        Caps {
            volume_textures: self.texture_create_3d.is_some() && self.texture_upload_3d.is_some(),
            color_write: self.color_target_write.is_some(),
            color_snapshot: self.color_snapshot.is_some(),
            depth_snapshot_into: self.depth_snapshot_into.is_some(),
            depth_as_color: self.depth_as_color.is_some(),
            depth_pair_as_color: self.depth_pair_as_color.is_some(),
            depth_readback: self.depth_readback.is_some(),
            rect_clear: self.clear_color_rect.is_some() && self.clear_depth_stencil_rect.is_some(),
            depth_bounds: self.set_depth_bounds.is_some(),
            blend_constant: self.set_blend_color.is_some(),
            depth_bias: self.set_depth_bias.is_some(),
            ordered_uploads: self.texture_upload_ordered != 0,
            immediate_present: false,
        }
    }
}

/// What a C backend offers beyond `rsx_draw_backend`
/// (`shattered_backend_extras`). Every callback may be NULL.
#[derive(Clone, Copy)]
#[repr(C)]
#[allow(missing_docs)]
pub struct BackendExtras {
    pub user: *mut c_void,
    /// 1: presents wait for the display, 0: they do not.
    pub set_display_sync: Option<unsafe extern "C" fn(*mut c_void, c_int)>,
    /// Fills GPU wait ns, GPU run ns and commits.
    pub stats: Option<unsafe extern "C" fn(*mut c_void, *mut u64)>,
    /// Both or neither.
    pub frame_gen_enabled: Option<unsafe extern "C" fn(*mut c_void) -> c_int>,
    pub frame_gen_set: Option<unsafe extern "C" fn(*mut c_void, c_int)>,
}

impl BackendExtras {
    /// Nothing extra.
    pub const NONE: Self = Self {
        user: ptr::null_mut(),
        set_display_sync: None,
        stats: None,
        frame_gen_enabled: None,
        frame_gen_set: None,
    };
}

/// A C backend as a [`RenderBackend`].
pub struct CBackendAdapter {
    table: RsxDrawBackend,
    extras: BackendExtras,
    /// The mode the backend is in. It starts with vsync.
    sync: DisplaySync,
    frame_gen: Option<CFrameGen>,
}

// SAFETY: `open` requires that the table may be called from the thread that owns
// the adapter. Nothing here is shared between threads.
unsafe impl Send for CBackendAdapter {}

struct CFrameGen {
    user: *mut c_void,
    enabled: unsafe extern "C" fn(*mut c_void) -> c_int,
    set: unsafe extern "C" fn(*mut c_void, c_int),
}

impl FrameGen for CFrameGen {
    fn enabled(&self) -> bool {
        // SAFETY: `CBackendAdapter::open` vouches for the extras.
        unsafe { (self.enabled)(self.user) != 0 }
    }
    fn set_enabled(&mut self, on: bool) {
        // SAFETY: as above.
        unsafe { (self.set)(self.user, c_int::from(on)) }
    }
}

/// Calls a callback of the C table, or gives the default when it is NULL.
macro_rules! c_call {
    ($self:ident.$name:ident($($arg:expr),*) or $default:expr) => {
        match $self.table.$name {
            // SAFETY: `open` vouches for the table. Pointers in the arguments
            // come from slices and references that outlive the call.
            Some(f) => unsafe { f($self.table.user, $($arg),*) },
            None => $default,
        }
    };
}

impl CBackendAdapter {
    /// Starts a C backend. `Err` holds what its `init` returned. The table is
    /// copied; dropping the adapter calls `shutdown`.
    ///
    /// # Safety
    /// Every callback in both tables must follow `rsx_draw_engine.h` and stay
    /// callable with its `user` pointer until the adapter is dropped, from
    /// whichever thread owns the adapter.
    pub unsafe fn open(table: RsxDrawBackend, extras: BackendExtras, w: u32, h: u32) -> Result<Self, i32> {
        let frame_gen = match (extras.frame_gen_enabled, extras.frame_gen_set) {
            (Some(enabled), Some(set)) => Some(CFrameGen { user: extras.user, enabled, set }),
            _ => None,
        };
        if let Some(init) = table.init {
            // SAFETY: the caller's promise.
            let rc = unsafe { init(table.user, w, h) };
            if rc != 0 {
                return Err(rc);
            }
        }
        Ok(Self { table, extras, sync: DisplaySync::Vsync, frame_gen })
    }

    fn bind_textures(
        &self,
        bind: Option<unsafe extern "C" fn(*mut c_void, *const u32, *const Sampler, u32)>,
        units: &[TextureBinding],
    ) {
        let mut textures = [0u32; MAX_TEXTURES];
        let mut samplers = [Sampler::default(); MAX_TEXTURES];
        let mut mask = 0u32;
        for &(unit, texture, sampler) in units {
            if let Some(slot) = textures.get_mut(usize::from(unit)) {
                *slot = raw_texture(texture);
                samplers[usize::from(unit)] = sampler;
                mask |= 1 << unit;
            }
        }
        if let Some(bind) = bind {
            // SAFETY: `open` vouches for the table. Both arrays have at least as
            // many entries as either kind of unit.
            unsafe { bind(self.table.user, textures.as_ptr(), samplers.as_ptr(), mask) }
        }
    }
}

impl Drop for CBackendAdapter {
    fn drop(&mut self) {
        c_call!(self.shutdown() or ());
    }
}

impl RenderBackend for CBackendAdapter {
    fn caps(&self) -> Caps {
        Caps { immediate_present: self.extras.set_display_sync.is_some(), ..self.table.caps() }
    }

    fn create_texture(&mut self, d: &TextureDesc) -> Option<Texture> {
        let format = d.format as u32;
        Texture::new(match d.shape {
            TextureShape::Flat { faces } => {
                c_call!(self.texture_create(format, d.width, d.height, d.mips, faces, d.remap, d.rsx_format) or 0)
            }
            TextureShape::Volume { depth } => {
                c_call!(self.texture_create_3d(format, d.width, d.height, depth, d.mips, d.remap, d.rsx_format) or 0)
            }
        })
    }

    fn upload_texture(&mut self, texture: Texture, u: &Upload<'_>) {
        let (t, src) = (texture.get(), u.rows.data.as_ptr().cast());
        match u.part {
            Part::Face(face) => {
                c_call!(self.texture_upload(t, face, u.mip, u.width, u.height, src, u.rows.row_bytes, u.rows.rows) or ());
            }
            Part::Slice(z) => {
                c_call!(self.texture_upload_3d(t, z, u.mip, u.width, u.height, src, u.rows.row_bytes) or ());
            }
        }
    }

    fn release_texture(&mut self, texture: Texture) {
        c_call!(self.texture_release(texture.get()) or ());
    }

    fn create_color_target(&mut self, d: &TargetDesc, seed: Option<Rows<'_>>) -> Option<ColorTarget> {
        let (rows, row_bytes) = seed.map_or((ptr::null(), 0), |s| (s.data.as_ptr().cast(), s.row_bytes));
        ColorTarget::new(c_call!(self.color_target_create(d.format as u32, d.width, d.height, rows, row_bytes) or 0))
    }

    fn write_color_target(&mut self, target: ColorTarget, r: Rect, rows: Rows<'_>) {
        c_call!(self.color_target_write(target.get(), r.x, r.y, r.w, r.h, rows.data.as_ptr().cast(), rows.row_bytes) or ());
    }

    fn release_color_target(&mut self, target: ColorTarget) {
        c_call!(self.color_target_release(target.get()) or ());
    }

    fn create_depth_target(&mut self, w: u32, h: u32) -> Option<DepthTarget> {
        DepthTarget::new(c_call!(self.depth_target_create(w, h) or 0))
    }

    fn release_depth_target(&mut self, target: DepthTarget) {
        c_call!(self.depth_target_release(target.get()) or ());
    }

    fn derive_texture(&mut self, from: &Derive) -> Option<Texture> {
        Texture::new(match *from {
            Derive::ColorView { src, remap, rsx_format } => c_call!(self.surface_view(src.get(), remap, rsx_format) or 0),
            Derive::ColorSnapshot { src } => c_call!(self.color_snapshot(src.get()) or 0),
            Derive::DepthSnapshot { src, w, h, into: None } => c_call!(self.depth_snapshot(src.get(), w, h) or 0),
            Derive::DepthSnapshot { src, into: Some(dst), .. } => c_call!(self.depth_snapshot_into(src.get(), dst.get()) or 0),
            Derive::DepthAsColor { src, w, h, rsx_format } => c_call!(self.depth_as_color(src.get(), w, h, rsx_format) or 0),
            Derive::DepthPairAsColor { src, below, split, w, h, rsx_format } => {
                c_call!(self.depth_pair_as_color(src.get(), below.get(), split, w, h, rsx_format) or 0)
            }
        })
    }

    fn create_pipeline(&mut self, d: &PipelineDesc<'_>) -> Option<Pipeline> {
        Pipeline::new(c_call!(self.pipeline_create(
            d.vs_hlsl.as_ptr(),
            d.ps_hlsl.as_ptr(),
            ptr::from_ref(d.state),
            ptr::from_ref(d.layout),
            d.stride,
            d.target_format as u32,
            d.target_count
        ) or 0))
    }

    fn release_pipeline(&mut self, pipeline: Pipeline) {
        c_call!(self.pipeline_release(pipeline.get()) or ());
    }

    /// The same calls in the same order as `rsx_draw_engine.c` makes them.
    fn draw(&mut self, p: &DrawPacket<'_>) {
        let mut colors = [0u32; MAX_COLOR_TARGETS];
        let count = p.colors.len().min(MAX_COLOR_TARGETS);
        for (slot, c) in colors.iter_mut().zip(p.colors) {
            *slot = c.get();
        }
        let depth = p.depth.map_or(0, DepthTarget::get);
        c_call!(self.bind_targets(colors.as_ptr(), count as u32, depth) or ());
        c_call!(self.bind_pipeline(p.pipeline.get()) or ());
        c_call!(self.bind_vs_constants(p.vs_constants.as_ptr().cast(), p.vs_constants.len() as u32) or ());
        c_call!(self.bind_ps_constants(p.ps_constants.as_ptr().cast(), p.ps_constants.len() as u32) or ());
        self.bind_textures(self.table.bind_textures, p.textures);
        self.bind_textures(self.table.bind_vertex_textures, p.vertex_textures);
        let d = &p.dynamic;
        let [x, y, w, h] = d.viewport;
        c_call!(self.set_viewport(x, y, w, h) or ());
        c_call!(self.set_scissor(d.scissor.x, d.scissor.y, d.scissor.w, d.scissor.h) or ());
        c_call!(self.set_stencil_ref(d.stencil_ref) or ());
        if let Some((min, max)) = d.depth_bounds {
            c_call!(self.set_depth_bounds(min, max) or ());
        }
        if let Some(rgba) = d.blend_constant {
            c_call!(self.set_blend_color(rgba.as_ptr()) or ());
        }
        if let Some(b) = d.depth_bias {
            c_call!(self.set_depth_bias(b.slope, b.units, b.depth_bits) or ());
        }
        let (indices, index_count) = p.indices.map_or((ptr::null(), 0), |i| (i.as_ptr(), i.len() as u32));
        c_call!(self.draw(p.topology as u32, p.vertices.as_ptr().cast(), p.vertex_count, p.stride, indices, index_count) or ());
    }

    fn clear(&mut self, clear: &Clear) {
        match *clear {
            Clear::Color { target, rgba, rect } => match rect {
                Some(r) if self.table.clear_color_rect.is_some() => {
                    c_call!(self.clear_color_rect(target.get(), rgba.as_ptr(), r.x, r.y, r.w, r.h) or ());
                }
                _ => c_call!(self.clear_color(target.get(), rgba.as_ptr()) or ()),
            },
            Clear::DepthStencil { target, depth, stencil, rect } => {
                let flags = if depth.is_some() { CLEAR_DEPTH } else { 0 } | if stencil.is_some() { CLEAR_STENCIL } else { 0 };
                let (z, s) = (depth.unwrap_or(0.0), stencil.unwrap_or(0));
                match rect {
                    Some(r) if self.table.clear_depth_stencil_rect.is_some() => {
                        c_call!(self.clear_depth_stencil_rect(target.get(), flags, z, s, r.x, r.y, r.w, r.h) or ());
                    }
                    _ => c_call!(self.clear_depth_stencil(target.get(), flags, z, s) or ()),
                }
            }
        }
    }

    fn submit_and_wait(&mut self, reason: FlushReason) {
        c_call!(self.submit_and_wait(reason.raw()) or ());
    }

    /// The C call reports nothing back, so true only says that it was made.
    fn read_color(&mut self, target: ColorTarget, r: Rect, out: &mut [u8], pitch: u32) -> bool {
        // The texel size is not known here. The rows must at least start inside.
        let rows = usize::try_from(u64::from(pitch) * u64::from(r.h.saturating_sub(1)));
        if r.w == 0 || r.h == 0 || self.table.readback.is_none() || rows.is_ok_and(|n| n >= out.len()) {
            return false;
        }
        c_call!(self.readback(target.get(), r.x, r.y, r.w, r.h, out.as_mut_ptr().cast(), pitch) or ());
        true
    }

    fn read_depth(&mut self, target: DepthTarget, r: Rect, out: &mut [f32]) -> bool {
        let need = u64::from(r.w) * u64::from(r.h);
        let pitch = r.w.checked_mul(4);
        let (Some(pitch), true) = (pitch, need > 0 && need <= out.len() as u64) else { return false };
        c_call!(self.depth_readback(target.get(), r.x, r.y, r.w, r.h, out.as_mut_ptr(), pitch) or -1) == 0
    }

    fn present(&mut self, info: &PresentInfo) {
        if info.sync != self.sync {
            if let Some(set) = self.extras.set_display_sync {
                // SAFETY: `open` vouches for the extras.
                unsafe { set(self.extras.user, c_int::from(info.sync == DisplaySync::Vsync)) }
            }
            self.sync = info.sync;
        }
        c_call!(self.present(info.target.get()) or ());
    }

    fn render_scale2(&self) -> u32 {
        c_call!(self.render_scale2() or 2)
    }

    fn stats(&self) -> FrameStats {
        let mut v = [0u64; 3];
        if let Some(stats) = self.extras.stats {
            // SAFETY: `open` vouches for the extras; the array has the three
            // entries the header asks for.
            unsafe { stats(self.extras.user, v.as_mut_ptr()) }
        }
        FrameStats { gpu_wait_ns: v[0], gpu_exec_ns: v[1], commits: v[2] }
    }

    fn frame_gen(&mut self) -> Option<&mut dyn FrameGen> {
        self.frame_gen.as_mut().map(|f| f as &mut dyn FrameGen)
    }
}

/// Makes the backend once the engine knows its size.
pub type Opener = Box<dyn FnMut(u32, u32) -> Option<Box<dyn RenderBackend>>>;

/// Constants bound for the next draw.
#[derive(Clone, Copy)]
struct Bytes {
    ptr: *const c_void,
    len: u32,
}

struct State {
    open: Option<Opener>,
    backend: Option<Box<dyn RenderBackend>>,
    caps: Caps,
    sync: DisplaySync,
    frame: u64,
    dropped_draws: u64,
    said: u32,

    // Collected for the next draw. The engine binds the constants before every
    // draw and leaves them alone until it returns, so they are not copied; a
    // draw takes them, and one that did not bind them again is dropped.
    colors: [Option<ColorTarget>; MAX_COLOR_TARGETS],
    color_count: u32,
    depth: Option<DepthTarget>,
    pipeline: Option<Pipeline>,
    vs: Option<Bytes>,
    ps: Option<Bytes>,
    textures: Vec<TextureBinding>,
    vertex_textures: Vec<TextureBinding>,
    dynamic: DynamicState,

    // What C leaves out of later calls.
    color_formats: BTreeMap<u32, Format>,
    volume_formats: BTreeMap<u32, Format>,
    snapshot_sizes: BTreeMap<u32, (u32, u32)>,
}

impl State {
    fn say(&mut self, bit: u32, text: &str) {
        if self.said & (1 << bit) == 0 {
            self.said |= 1 << bit;
            eprintln!("[render adapter] {text}");
        }
    }
}

/// `table` comes first, so a pointer to it is a pointer to the whole.
#[repr(C)]
struct Exported {
    table: RsxDrawBackend,
    state: State,
}

/// A C table with a Rust backend behind it. Dropping it shuts the backend down.
/// The engine must have let go of the table by then.
pub struct ExportedBackend(NonNull<Exported>);

/// A C table for a running backend. `init` succeeds without doing anything.
pub fn export_rsx_draw_backend(backend: Box<dyn RenderBackend>) -> ExportedBackend {
    let caps = backend.caps();
    ExportedBackend::new(caps, None, Some(backend))
}

impl ExportedBackend {
    /// A C table whose backend is made by `init`. `caps` must be what the
    /// backend reports then; `init` fails if it is not.
    pub fn lazy(caps: Caps, open: Opener) -> Self {
        Self::new(caps, Some(open), None)
    }

    /// A C table that sends every call through the trait and back to `inner`.
    /// A callback that `inner` does not have is missing here too, whether or
    /// not a [`Caps`] flag stands for it.
    ///
    /// # Safety
    /// As for [`CBackendAdapter::open`], until the result is dropped.
    pub unsafe fn passthrough(inner: RsxDrawBackend, extras: BackendExtras) -> Self {
        let caps = Caps { immediate_present: extras.set_display_sync.is_some(), ..inner.caps() };
        let open: Opener = Box::new(move |w, h| {
            // SAFETY: the caller's promise covers every later `init`.
            let c = unsafe { CBackendAdapter::open(inner, extras, w, h) }.ok()?;
            Some(Box::new(c) as Box<dyn RenderBackend>)
        });
        let out = Self::lazy(caps, open);
        // SAFETY: nobody else has the pointer yet.
        let table = unsafe { &mut (*out.0.as_ptr()).table };
        // Callback by callback and not by flag: a flag stands for a pair, and
        // the engine asks for each half on its own.
        let full = export_table(&Caps { ordered_uploads: caps.ordered_uploads, ..Caps::ALL });
        *table = RsxDrawBackend { user: table.user, ..full };
        let (init, shutdown) = (table.init, table.shutdown);
        table.drop_missing(&inner);
        (table.init, table.shutdown) = (init, shutdown);
        out
    }

    fn new(caps: Caps, open: Option<Opener>, backend: Option<Box<dyn RenderBackend>>) -> Self {
        let state = State {
            open,
            backend,
            caps,
            sync: DisplaySync::Vsync,
            frame: 0,
            dropped_draws: 0,
            said: 0,
            colors: [None; MAX_COLOR_TARGETS],
            color_count: 0,
            depth: None,
            pipeline: None,
            vs: None,
            ps: None,
            textures: Vec::with_capacity(MAX_TEXTURES),
            vertex_textures: Vec::with_capacity(MAX_VERTEX_TEXTURES),
            dynamic: DynamicState::default(),
            color_formats: BTreeMap::new(),
            volume_formats: BTreeMap::new(),
            snapshot_sizes: BTreeMap::new(),
        };
        let raw = NonNull::from(Box::leak(Box::new(Exported { table: export_table(&caps), state })));
        // SAFETY: freshly leaked, no other pointer to it exists.
        unsafe { (*raw.as_ptr()).table.user = raw.as_ptr().cast() };
        Self(raw)
    }

    /// The table for `rsx_draw_engine_set_backend`. Valid until `self` is
    /// dropped.
    pub fn as_ptr(&self) -> *const RsxDrawBackend {
        self.0.as_ptr().cast()
    }
    /// A copy of the table.
    pub fn table(&self) -> RsxDrawBackend {
        // SAFETY: `table` is never written after `new`.
        unsafe { (*self.0.as_ptr()).table }
    }
    /// Draws that were not passed on. 0 in a healthy run.
    pub fn dropped_draws(&self) -> u64 {
        // SAFETY: the engine calls the table on this thread or not at all while
        // the owner looks at it (see `shattered_render_dropped_draws`).
        unsafe { (*self.0.as_ptr()).state.dropped_draws }
    }
    /// What later presents ask for.
    pub fn set_display_sync(&mut self, sync: DisplaySync) {
        // SAFETY: as in `dropped_draws`.
        unsafe { (*self.0.as_ptr()).state.sync = sync }
    }
}

impl Drop for ExportedBackend {
    fn drop(&mut self) {
        // SAFETY: made by `Box::leak` in `new`, and freed only here.
        drop(unsafe { Box::from_raw(self.0.as_ptr()) });
    }
}

/// The table for a set of flags: the only place that decides what is NULL.
fn export_table(caps: &Caps) -> RsxDrawBackend {
    macro_rules! when {
        ($flag:ident, $f:expr) => {
            if caps.$flag { Some($f) } else { None }
        };
    }
    RsxDrawBackend {
        user: ptr::null_mut(),
        init: Some(x_init),
        shutdown: Some(x_shutdown),
        submit_and_wait: Some(x_submit_and_wait),
        texture_create: Some(x_texture_create),
        texture_upload: Some(x_texture_upload),
        texture_release: Some(x_texture_release),
        color_target_create: Some(x_color_target_create),
        color_target_release: Some(x_color_target_release),
        color_target_write: when!(color_write, x_color_target_write),
        surface_view: Some(x_surface_view),
        depth_target_create: Some(x_depth_target_create),
        depth_target_release: Some(x_depth_target_release),
        depth_snapshot: Some(x_depth_snapshot),
        pipeline_create: Some(x_pipeline_create),
        pipeline_release: Some(x_pipeline_release),
        bind_targets: Some(x_bind_targets),
        bind_pipeline: Some(x_bind_pipeline),
        bind_vs_constants: Some(x_bind_vs_constants),
        bind_ps_constants: Some(x_bind_ps_constants),
        bind_textures: Some(x_bind_textures),
        bind_vertex_textures: Some(x_bind_vertex_textures),
        set_viewport: Some(x_set_viewport),
        set_scissor: Some(x_set_scissor),
        set_stencil_ref: Some(x_set_stencil_ref),
        set_depth_bounds: when!(depth_bounds, x_set_depth_bounds),
        set_blend_color: when!(blend_constant, x_set_blend_color),
        set_depth_bias: when!(depth_bias, x_set_depth_bias),
        draw: Some(x_draw),
        clear_color: Some(x_clear_color),
        clear_depth_stencil: Some(x_clear_depth_stencil),
        present: Some(x_present),
        readback: Some(x_readback),
        depth_readback: when!(depth_readback, x_depth_readback),
        color_snapshot: when!(color_snapshot, x_color_snapshot),
        texture_create_3d: when!(volume_textures, x_texture_create_3d),
        texture_upload_3d: when!(volume_textures, x_texture_upload_3d),
        texture_upload_ordered: c_int::from(caps.ordered_uploads),
        depth_as_color: when!(depth_as_color, x_depth_as_color),
        depth_pair_as_color: when!(depth_pair_as_color, x_depth_pair_as_color),
        clear_color_rect: when!(rect_clear, x_clear_color_rect),
        clear_depth_stencil_rect: when!(rect_clear, x_clear_depth_stencil_rect),
        depth_snapshot_into: when!(depth_snapshot_into, x_depth_snapshot_into),
        // Shortcuts around `draw` and `bind_vs_constants`, which the trait takes
        // as one packet: the engine uses those two instead.
        draw_reserve: None,
        draw_reserved: None,
        bind_vs_constant_rows: None,
        render_scale2: Some(x_render_scale2),
        // Only faster, and the trait has no word for it: the engine takes a depth
        // texture taller than its target through guest memory.
        depth_tail_as_color: None,
    }
}

// ---- the callbacks of an exported table ------------------------------------
//
// SAFETY for all of them: `user` is the pointer `ExportedBackend::new` stored in
// the table, alive until the owner drops it, and the engine makes one call at a
// time from one thread. Pointers in the arguments are valid for the sizes that
// `rsx_draw_engine.h` gives them until the call returns; those of
// `bind_vs_constants` and `bind_ps_constants` until the next `draw` returns.

/// Runs `f` on the state behind `user`. A panic ends here.
///
/// # Safety
/// See above.
unsafe fn with_state<R>(user: *mut c_void, failed: R, f: impl FnOnce(&mut State) -> R) -> R {
    let Some(this) = NonNull::new(user.cast::<Exported>()) else { return failed };
    // SAFETY: the engine makes one call at a time, so this is the only
    // reference. It covers `state` alone: the engine may read `table` meanwhile.
    let state = unsafe { &mut (*this.as_ptr()).state };
    match catch_unwind(AssertUnwindSafe(|| f(state))) {
        Ok(r) => r,
        Err(_) => {
            state.say(0, "a backend call panicked and had no effect (said once)");
            failed
        }
    }
}

/// The same with the backend, when `init` has made one.
///
/// # Safety
/// See above.
unsafe fn with_backend<R: Copy>(user: *mut c_void, failed: R, f: impl FnOnce(&mut dyn RenderBackend) -> R) -> R {
    // SAFETY: passed on.
    unsafe {
        with_state(user, failed, |s| match &mut s.backend {
            Some(b) => f(&mut **b),
            None => failed,
        })
    }
}

/// A C array as a slice. `None`: NULL, misaligned or too large to be real.
///
/// # Safety
/// `ptr` must be NULL or valid for `len` elements for as long as `'a`.
unsafe fn array<'a, T>(ptr: *const T, len: Option<usize>) -> Option<&'a [T]> {
    let len = len?;
    if len == 0 {
        return Some(&[]);
    }
    let fits = len.checked_mul(size_of::<T>()).is_some_and(|n| n <= isize::MAX as usize);
    if ptr.is_null() || !ptr.is_aligned() || !fits {
        return None;
    }
    // SAFETY: checked above, the rest is the caller's promise.
    Some(unsafe { core::slice::from_raw_parts(ptr, len) })
}

/// `array` for memory that is written.
///
/// # Safety
/// As for `array`, and nothing else may use the memory during `'a`.
unsafe fn array_mut<'a, T>(ptr: *mut T, len: Option<usize>) -> Option<&'a mut [T]> {
    // SAFETY: only the checks are used.
    unsafe { array::<T>(ptr, len)? };
    let len = len.filter(|n| *n > 0)?;
    // SAFETY: checked by `array`, the rest is the caller's promise.
    Some(unsafe { core::slice::from_raw_parts_mut(ptr, len) })
}

fn product(a: u32, b: u32) -> Option<usize> {
    (a as usize).checked_mul(b as usize)
}

/// Bytes of `rows` rows `pitch` apart, the last one only `last` long.
fn image_bytes(pitch: u32, rows: u32, last: Option<usize>) -> Option<usize> {
    match rows.checked_sub(1) {
        None => Some(0),
        Some(n) => product(pitch, n)?.checked_add(last?),
    }
}

unsafe extern "C" fn x_init(user: *mut c_void, w: u32, h: u32) -> c_int {
    // SAFETY: see above.
    unsafe {
        with_state(user, -1, |s| {
            if let Some(open) = &mut s.open {
                s.backend = None;
                let Some(backend) = open(w, h) else { return -1 };
                if backend.caps() != s.caps {
                    s.say(1, "the backend can do something else than its table says; not started");
                    return -1;
                }
                s.backend = Some(backend);
            }
            if s.backend.is_some() { 0 } else { -1 }
        })
    }
}

unsafe extern "C" fn x_shutdown(user: *mut c_void) {
    // SAFETY: see above.
    unsafe {
        with_state(user, (), |s| {
            s.color_formats.clear();
            s.volume_formats.clear();
            s.snapshot_sizes.clear();
            (s.vs, s.ps) = (None, None);
            s.backend = None;
        })
    }
}

unsafe extern "C" fn x_submit_and_wait(user: *mut c_void, reason: u32) {
    // SAFETY: see above.
    unsafe { with_backend(user, (), |b| b.submit_and_wait(FlushReason::from_raw(reason))) }
}

unsafe extern "C" fn x_texture_create(
    user: *mut c_void, fmt: u32, width: u32, height: u32, mips: u32, faces: u32, remap: u32, rsx_format: u32,
) -> u32 {
    let Some(format) = Format::from_raw(fmt) else { return 0 };
    let desc = TextureDesc { format, width, height, shape: TextureShape::Flat { faces }, mips, remap, rsx_format };
    // SAFETY: see above.
    unsafe { with_backend(user, 0, |b| raw_texture(b.create_texture(&desc))) }
}

unsafe extern "C" fn x_texture_upload(
    user: *mut c_void, texture: u32, face: u32, mip: u32, width: u32, height: u32, src: *const c_void, row_bytes: u32,
    rows: u32,
) {
    let Some(texture) = Texture::new(texture) else { return };
    // SAFETY: `rows` rows of `row_bytes` each (rsx_draw_engine.c, staging).
    let Some(data) = (unsafe { array(src.cast::<u8>(), product(row_bytes, rows)) }) else { return };
    let up = Upload { part: Part::Face(face), mip, width, height, rows: Rows { data, row_bytes, rows } };
    // SAFETY: see above.
    unsafe { with_backend(user, (), |b| b.upload_texture(texture, &up)) }
}

unsafe extern "C" fn x_texture_release(user: *mut c_void, texture: u32) {
    let Some(t) = Texture::new(texture) else { return };
    // SAFETY: see above.
    unsafe {
        with_state(user, (), |s| {
            s.volume_formats.remove(&texture);
            s.snapshot_sizes.remove(&texture);
            if let Some(b) = &mut s.backend {
                b.release_texture(t);
            }
        })
    }
}

unsafe extern "C" fn x_color_target_create(
    user: *mut c_void, fmt: u32, width: u32, height: u32, seed: *const c_void, seed_row_bytes: u32,
) -> u32 {
    let Some(format) = Format::from_raw(fmt) else { return 0 };
    let bytes = image_bytes(seed_row_bytes, height, product(width, 4).map(|n| n.min(seed_row_bytes as usize)));
    let seed = if seed.is_null() {
        None
    } else {
        // SAFETY: R, G, B, A rows of the target's size.
        unsafe { array(seed.cast::<u8>(), bytes) }.map(|data| Rows { data, row_bytes: seed_row_bytes, rows: height })
    };
    // SAFETY: see above.
    unsafe {
        with_state(user, 0, |s| {
            let Some(b) = &mut s.backend else { return 0 };
            let Some(t) = b.create_color_target(&TargetDesc { format, width, height }, seed) else { return 0 };
            s.color_formats.insert(t.get(), format);
            t.get()
        })
    }
}

unsafe extern "C" fn x_color_target_release(user: *mut c_void, surface: u32) {
    let Some(t) = ColorTarget::new(surface) else { return };
    // SAFETY: see above.
    unsafe {
        with_state(user, (), |s| {
            s.color_formats.remove(&surface);
            if let Some(b) = &mut s.backend {
                b.release_color_target(t);
            }
        })
    }
}

unsafe extern "C" fn x_color_target_write(
    user: *mut c_void, surface: u32, x: u32, y: u32, w: u32, h: u32, rows: *const c_void, row_bytes: u32,
) {
    let Some(target) = ColorTarget::new(surface) else { return };
    let bytes = image_bytes(row_bytes, h, product(w, 4).map(|n| n.min(row_bytes as usize)));
    // SAFETY: R, G, B, A rows of the rectangle's size.
    let Some(data) = (unsafe { array(rows.cast::<u8>(), bytes) }) else { return };
    let rows = Rows { data, row_bytes, rows: h };
    // SAFETY: see above.
    unsafe { with_backend(user, (), |b| b.write_color_target(target, Rect { x, y, w, h }, rows)) }
}

/// # Safety
/// See above.
unsafe fn derive(user: *mut c_void, from: &Derive) -> u32 {
    // SAFETY: passed on.
    unsafe { with_backend(user, 0, |b| raw_texture(b.derive_texture(from))) }
}

unsafe extern "C" fn x_surface_view(user: *mut c_void, surface: u32, remap: u32, rsx_format: u32) -> u32 {
    let Some(src) = ColorTarget::new(surface) else { return 0 };
    // SAFETY: see above.
    unsafe { derive(user, &Derive::ColorView { src, remap, rsx_format }) }
}

unsafe extern "C" fn x_color_snapshot(user: *mut c_void, surface: u32) -> u32 {
    let Some(src) = ColorTarget::new(surface) else { return 0 };
    // SAFETY: see above.
    unsafe { derive(user, &Derive::ColorSnapshot { src }) }
}

unsafe extern "C" fn x_depth_target_create(user: *mut c_void, w: u32, h: u32) -> u32 {
    // SAFETY: see above.
    unsafe { with_backend(user, 0, |b| b.create_depth_target(w, h).map_or(0, DepthTarget::get)) }
}

unsafe extern "C" fn x_depth_target_release(user: *mut c_void, depth: u32) {
    let Some(t) = DepthTarget::new(depth) else { return };
    // SAFETY: see above.
    unsafe { with_backend(user, (), |b| b.release_depth_target(t)) }
}

unsafe extern "C" fn x_depth_snapshot(user: *mut c_void, depth: u32, w: u32, h: u32) -> u32 {
    let Some(src) = DepthTarget::new(depth) else { return 0 };
    // SAFETY: see above.
    unsafe {
        let t = derive(user, &Derive::DepthSnapshot { src, w, h, into: None });
        if t != 0 {
            with_state(user, (), |s| {
                s.snapshot_sizes.insert(t, (w, h));
            });
        }
        t
    }
}

unsafe extern "C" fn x_depth_snapshot_into(user: *mut c_void, depth: u32, dst: u32) -> u32 {
    let (Some(src), into @ Some(_)) = (DepthTarget::new(depth), Texture::new(dst)) else { return 0 };
    // SAFETY: see above.
    unsafe {
        // C leaves the size out: it is that of the snapshot `dst` came from.
        let size = with_state(user, None, |s| s.snapshot_sizes.get(&dst).copied());
        let Some((w, h)) = size else { return 0 };
        derive(user, &Derive::DepthSnapshot { src, w, h, into })
    }
}

unsafe extern "C" fn x_render_scale2(user: *mut c_void) -> u32 {
    // SAFETY: see above.
    unsafe { with_backend(user, 2, |b| b.render_scale2()) }
}

unsafe extern "C" fn x_depth_as_color(user: *mut c_void, depth: u32, w: u32, h: u32, rsx_format: u32) -> u32 {
    let Some(src) = DepthTarget::new(depth) else { return 0 };
    // SAFETY: see above.
    unsafe { derive(user, &Derive::DepthAsColor { src, w, h, rsx_format }) }
}

unsafe extern "C" fn x_depth_pair_as_color(
    user: *mut c_void, depth: u32, below: u32, split: u32, w: u32, h: u32, rsx_format: u32,
) -> u32 {
    let (Some(src), Some(below)) = (DepthTarget::new(depth), DepthTarget::new(below)) else { return 0 };
    // SAFETY: see above.
    unsafe { derive(user, &Derive::DepthPairAsColor { src, below, split, w, h, rsx_format }) }
}

unsafe extern "C" fn x_pipeline_create(
    user: *mut c_void, vs: *const c_char, ps: *const c_char, rs: *const RenderState, layout: *const VertexLayout,
    stride: u32, fmt: u32, target_count: u32,
) -> u32 {
    let Some(target_format) = Format::from_raw(fmt) else { return 0 };
    if vs.is_null() || ps.is_null() {
        return 0;
    }
    // SAFETY: NUL-terminated texts and two plain C structs without invalid
    // values, all valid during the call.
    let (vs_hlsl, ps_hlsl, state, layout) = unsafe {
        let (Some([state]), Some([layout])) = (array(rs, Some(1)), array(layout, Some(1))) else { return 0 };
        (CStr::from_ptr(vs), CStr::from_ptr(ps), state, layout)
    };
    let desc = PipelineDesc { vs_hlsl, ps_hlsl, state, layout, stride, target_format, target_count };
    // SAFETY: see above.
    unsafe { with_backend(user, 0, |b| b.create_pipeline(&desc).map_or(0, Pipeline::get)) }
}

unsafe extern "C" fn x_pipeline_release(user: *mut c_void, pipeline: u32) {
    let Some(p) = Pipeline::new(pipeline) else { return };
    // SAFETY: see above.
    unsafe { with_backend(user, (), |b| b.release_pipeline(p)) }
}

unsafe extern "C" fn x_bind_targets(user: *mut c_void, surfaces: *const u32, count: u32, depth: u32) {
    // SAFETY: `count` handles.
    let list = unsafe { array(surfaces, Some(count as usize)) }.unwrap_or_default();
    // SAFETY: see above.
    unsafe {
        with_state(user, (), |s| {
            s.color_count = count;
            s.colors = core::array::from_fn(|i| list.get(i).copied().and_then(ColorTarget::new));
            s.depth = DepthTarget::new(depth);
        })
    }
}

unsafe extern "C" fn x_bind_pipeline(user: *mut c_void, pipeline: u32) {
    // SAFETY: see above.
    unsafe { with_state(user, (), |s| s.pipeline = Pipeline::new(pipeline)) }
}

unsafe extern "C" fn x_bind_vs_constants(user: *mut c_void, ptr: *const c_void, len: u32) {
    // SAFETY: see above.
    unsafe { with_state(user, (), |s| s.vs = Some(Bytes { ptr, len })) }
}

unsafe extern "C" fn x_bind_ps_constants(user: *mut c_void, ptr: *const c_void, len: u32) {
    // SAFETY: see above.
    unsafe { with_state(user, (), |s| s.ps = Some(Bytes { ptr, len })) }
}

/// # Safety
/// Both arrays must be NULL or have an entry for every unit in `mask`.
unsafe fn collect_units(out: &mut Vec<TextureBinding>, units: u8, textures: *const u32, samplers: *const Sampler, mask: u32) {
    out.clear();
    for unit in (0..units).filter(|u| mask >> u & 1 != 0) {
        // Only units in the mask are read: the engine leaves the others unset.
        // SAFETY: the caller's promise.
        let (texture, sampler) = unsafe {
            (
                if textures.is_null() { 0 } else { textures.add(usize::from(unit)).read() },
                if samplers.is_null() { Sampler::default() } else { samplers.add(usize::from(unit)).read() },
            )
        };
        out.push((unit, Texture::new(texture), sampler));
    }
}

unsafe extern "C" fn x_bind_textures(user: *mut c_void, textures: *const u32, samplers: *const Sampler, mask: u32) {
    // SAFETY: see above; both arrays have an entry for every unit.
    unsafe { with_state(user, (), |s| collect_units(&mut s.textures, MAX_TEXTURES as u8, textures, samplers, mask)) }
}

unsafe extern "C" fn x_bind_vertex_textures(user: *mut c_void, textures: *const u32, samplers: *const Sampler, mask: u32) {
    // SAFETY: see above; both arrays have an entry for every unit.
    unsafe { with_state(user, (), |s| collect_units(&mut s.vertex_textures, MAX_VERTEX_TEXTURES as u8, textures, samplers, mask)) }
}

unsafe extern "C" fn x_set_viewport(user: *mut c_void, x: f32, y: f32, w: f32, h: f32) {
    // SAFETY: see above.
    unsafe { with_state(user, (), |s| s.dynamic.viewport = [x, y, w, h]) }
}

unsafe extern "C" fn x_set_scissor(user: *mut c_void, x: u32, y: u32, w: u32, h: u32) {
    // SAFETY: see above.
    unsafe { with_state(user, (), |s| s.dynamic.scissor = Rect { x, y, w, h }) }
}

unsafe extern "C" fn x_set_stencil_ref(user: *mut c_void, stencil_ref: u32) {
    // SAFETY: see above.
    unsafe { with_state(user, (), |s| s.dynamic.stencil_ref = stencil_ref) }
}

unsafe extern "C" fn x_set_depth_bounds(user: *mut c_void, min: f32, max: f32) {
    // SAFETY: see above.
    unsafe { with_state(user, (), |s| s.dynamic.depth_bounds = Some((min, max))) }
}

unsafe extern "C" fn x_set_blend_color(user: *mut c_void, rgba: *const f32) {
    // SAFETY: four floats.
    let Some(&[r, g, b, a]) = (unsafe { array(rgba, Some(4)) }) else { return };
    // SAFETY: see above.
    unsafe { with_state(user, (), |s| s.dynamic.blend_constant = Some([r, g, b, a])) }
}

unsafe extern "C" fn x_set_depth_bias(user: *mut c_void, slope: f32, units: f32, depth_bits: u32) {
    // SAFETY: see above.
    unsafe { with_state(user, (), |s| s.dynamic.depth_bias = Some(DepthBias { slope, units, depth_bits })) }
}

unsafe extern "C" fn x_draw(
    user: *mut c_void, topology: u32, vertices: *const c_void, vertex_count: u32, stride: u32, indices: *const u32,
    index_count: u32,
) {
    // SAFETY: see above.
    let done = unsafe {
        with_state(user, false, |s| {
            let (vs, ps) = (s.vs.take(), s.ps.take());
            let packet = (|| {
                let mut colors = [ColorTarget::new(1)?; MAX_COLOR_TARGETS];
                let count = usize::try_from(s.color_count).ok().filter(|n| *n <= MAX_COLOR_TARGETS)?;
                for (slot, bound) in colors.iter_mut().zip(&s.colors[..count]) {
                    *slot = (*bound)?;
                }
                let (vs, ps) = (vs?, ps?);
                Some((
                    (colors, count),
                    s.pipeline?,
                    Topology::from_raw(topology)?,
                    array(vs.ptr.cast::<u8>(), Some(vs.len as usize))?,
                    array(ps.ptr.cast::<u8>(), Some(ps.len as usize))?,
                    array(vertices.cast::<u8>(), product(vertex_count, stride))?,
                    if indices.is_null() { None } else { Some(array(indices, Some(index_count as usize))?) },
                ))
            })();
            let Some(((colors, count), pipeline, topology, vs_constants, ps_constants, vertices, indices)) = packet else {
                s.say(2, "a draw came without everything it needs and was dropped (said once)");
                return false;
            };
            let Some(backend) = &mut s.backend else { return false };
            backend.draw(&DrawPacket {
                colors: &colors[..count],
                depth: s.depth,
                pipeline,
                vs_constants,
                ps_constants,
                textures: &s.textures,
                vertex_textures: &s.vertex_textures,
                dynamic: s.dynamic,
                topology,
                vertices,
                vertex_count,
                stride,
                indices,
            });
            true
        })
    };
    if !done {
        // SAFETY: see above.
        unsafe { with_state(user, (), |s| s.dropped_draws += 1) }
    }
}

/// # Safety
/// See above; `rgba` is NULL or four floats.
unsafe fn clear_color(user: *mut c_void, surface: u32, rgba: *const f32, rect: Option<Rect>) {
    let Some(target) = ColorTarget::new(surface) else { return };
    // SAFETY: the caller's promise.
    unsafe {
        let Some(&[r, g, b, a]) = array(rgba, Some(4)) else { return };
        with_backend(user, (), |be| be.clear(&Clear::Color { target, rgba: [r, g, b, a], rect }));
    }
}

/// # Safety
/// See above.
unsafe fn clear_depth_stencil(user: *mut c_void, depth: u32, flags: u32, z: f32, stencil: u8, rect: Option<Rect>) {
    let Some(target) = DepthTarget::new(depth) else { return };
    let clear = Clear::DepthStencil {
        target,
        depth: (flags & CLEAR_DEPTH != 0).then_some(z),
        stencil: (flags & CLEAR_STENCIL != 0).then_some(stencil),
        rect,
    };
    // SAFETY: passed on.
    unsafe { with_backend(user, (), |b| b.clear(&clear)) }
}

unsafe extern "C" fn x_clear_color(user: *mut c_void, surface: u32, rgba: *const f32) {
    // SAFETY: see above.
    unsafe { clear_color(user, surface, rgba, None) }
}

unsafe extern "C" fn x_clear_color_rect(user: *mut c_void, surface: u32, rgba: *const f32, x: u32, y: u32, w: u32, h: u32) {
    // SAFETY: see above.
    unsafe { clear_color(user, surface, rgba, Some(Rect { x, y, w, h })) }
}

unsafe extern "C" fn x_clear_depth_stencil(user: *mut c_void, depth: u32, flags: u32, z: f32, stencil: u8) {
    // SAFETY: see above.
    unsafe { clear_depth_stencil(user, depth, flags, z, stencil, None) }
}

unsafe extern "C" fn x_clear_depth_stencil_rect(
    user: *mut c_void, depth: u32, flags: u32, z: f32, stencil: u8, x: u32, y: u32, w: u32, h: u32,
) {
    // SAFETY: see above.
    unsafe { clear_depth_stencil(user, depth, flags, z, stencil, Some(Rect { x, y, w, h })) }
}

unsafe extern "C" fn x_present(user: *mut c_void, surface: u32) {
    let Some(target) = ColorTarget::new(surface) else { return };
    // SAFETY: see above.
    unsafe {
        with_state(user, (), |s| {
            let info = PresentInfo { target, sync: s.sync, frame: s.frame };
            if let Some(b) = &mut s.backend {
                b.present(&info);
                s.frame += 1;
            }
        })
    }
}

unsafe extern "C" fn x_readback(
    user: *mut c_void, surface: u32, x: u32, y: u32, w: u32, h: u32, out: *mut c_void, pitch: u32,
) {
    let Some(target) = ColorTarget::new(surface) else { return };
    // SAFETY: `out` holds `h` rows in the target's own format, `pitch` apart.
    unsafe {
        with_state(user, (), |s| {
            // The size of a row needs the format. A handle this table did not
            // give out has none, so nothing is written for it.
            let row = s.color_formats.get(&surface).and_then(|f| product(w, f.bytes_per_texel()));
            let bytes = row.filter(|n| *n <= pitch as usize).and_then(|n| image_bytes(pitch, h, Some(n)));
            let (Some(out), Some(b)) = (array_mut(out.cast::<u8>(), bytes), &mut s.backend) else { return };
            b.read_color(target, Rect { x, y, w, h }, out, pitch);
        })
    }
}

unsafe extern "C" fn x_depth_readback(
    user: *mut c_void, depth: u32, x: u32, y: u32, w: u32, h: u32, out: *mut f32, pitch: u32,
) -> c_int {
    let (Some(target), Some(row)) = (DepthTarget::new(depth), product(w, 4)) else { return -1 };
    if row > pitch as usize || row == 0 || h == 0 || pitch % 4 != 0 {
        return -1;
    }
    let rect = Rect { x, y, w, h };
    // SAFETY: `out` holds `h` rows of `w` floats, `pitch` apart.
    unsafe {
        let floats = image_bytes(pitch, h, Some(row)).map(|n| n / 4);
        let Some(out) = array_mut(out, floats) else { return -1 };
        with_backend(user, -1, |b| {
            if row == pitch as usize {
                return if b.read_depth(target, rect, out) { 0 } else { -1 };
            }
            // The trait has no gaps between rows. Nothing is written on failure.
            let mut tight = vec![0f32; w as usize * h as usize];
            if !b.read_depth(target, rect, &mut tight) {
                return -1;
            }
            for (to, from) in out.chunks_mut(pitch as usize / 4).zip(tight.chunks_exact(w as usize)) {
                to[..from.len()].copy_from_slice(from);
            }
            0
        })
    }
}

unsafe extern "C" fn x_texture_create_3d(
    user: *mut c_void, fmt: u32, width: u32, height: u32, depth: u32, mips: u32, remap: u32, rsx_format: u32,
) -> u32 {
    let Some(format) = Format::from_raw(fmt) else { return 0 };
    let desc = TextureDesc { format, width, height, shape: TextureShape::Volume { depth }, mips, remap, rsx_format };
    // SAFETY: see above.
    unsafe {
        with_state(user, 0, |s| {
            let t = s.backend.as_mut().map_or(0, |b| raw_texture(b.create_texture(&desc)));
            if t != 0 {
                s.volume_formats.insert(t, format);
            }
            t
        })
    }
}

unsafe extern "C" fn x_texture_upload_3d(
    user: *mut c_void, texture: u32, z: u32, mip: u32, width: u32, height: u32, src: *const c_void, row_bytes: u32,
) {
    let Some(t) = Texture::new(texture) else { return };
    // SAFETY: `src` holds one slice: `row_bytes` for each row of texels or
    // blocks.
    unsafe {
        with_state(user, (), |s| {
            let Some(rows) = s.volume_formats.get(&texture).map(|f| f.rows(height)) else { return };
            let (Some(data), Some(b)) = (array(src.cast::<u8>(), product(row_bytes, rows)), &mut s.backend) else { return };
            b.upload_texture(t, &Upload { part: Part::Slice(z), mip, width, height, rows: Rows { data, row_bytes, rows } });
        })
    }
}

// ---- for the port ----------------------------------------------------------

/// Puts the Rust trait between the engine and `inner` (step R0). Hand the result
/// to `rsx_draw_engine_set_backend`. NULL if `inner` is NULL. `extras` may be
/// NULL.
///
/// # Safety
/// `inner` and `extras` must be NULL or valid now; their callbacks must follow
/// `rsx_draw_engine.h` until `shattered_render_free`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_render_passthrough(
    inner: *const RsxDrawBackend, extras: *const BackendExtras,
) -> *const RsxDrawBackend {
    // SAFETY: the caller's promise.
    unsafe {
        let Some(&[inner]) = array(inner, Some(1)) else { return ptr::null() };
        let extras = extras.as_ref().copied().unwrap_or(BackendExtras::NONE);
        let out = ExportedBackend::passthrough(inner, extras);
        let raw = out.as_ptr();
        core::mem::forget(out);
        raw
    }
}

/// Shuts down and frees what `shattered_render_passthrough` made. NULL is fine.
///
/// # Safety
/// `table` must come from `shattered_render_passthrough`, once, and the engine
/// must no longer use it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_render_free(table: *const RsxDrawBackend) {
    if let Some(p) = NonNull::new(table.cast_mut().cast::<Exported>()) {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(ExportedBackend(p))));
    }
}

/// 1: later presents wait for the display. 0: they do not. Call it on the
/// engine's thread.
///
/// # Safety
/// `table` must be NULL or come from `shattered_render_passthrough`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_render_set_display_sync(table: *const RsxDrawBackend, vsync: c_int) {
    let sync = if vsync != 0 { DisplaySync::Vsync } else { DisplaySync::Immediate };
    // SAFETY: the table is the start of an `Exported` made by `Box`.
    unsafe { with_state(table.cast_mut().cast(), (), |s| s.sync = sync) }
}

/// Draws the adapter could not pass on. 0 in a healthy run. Call it on the
/// engine's thread.
///
/// # Safety
/// As for `shattered_render_set_display_sync`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_render_dropped_draws(table: *const RsxDrawBackend) -> u64 {
    // SAFETY: as above.
    unsafe { with_state(table.cast_mut().cast(), 0, |s| s.dropped_draws) }
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<RsxDrawBackend>() == 8 * (1 + 46 + 1));
    assert!(size_of::<RenderState>() == 4 * 35 && RenderState::COUNT == 35);
    assert!(size_of::<VertexLayout>() == 44);
    assert!(size_of::<Sampler>() == 16);
    assert!(size_of::<Option<Texture>>() == 4);
    assert!(offset_of!(Exported, table) == 0);
};
