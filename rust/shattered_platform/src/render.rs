//! What the engine asks of a graphics backend, without naming a graphics API.
//!
//! The data types mirror `rsx_draw_engine.h`, `rsx_primitives.h` and
//! `rsx_vertex_compact.h` field by field, so an adapter only passes them on.

use core::ffi::CStr;
use core::num::NonZeroU32;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Colour targets one draw can name (`RSX_BE_MAX_COLOR_TARGETS`).
pub const MAX_COLOR_TARGETS: usize = 4;
/// Fragment texture units (`RSX_BE_MAX_TEXTURES`).
pub const MAX_TEXTURES: usize = 16;
/// Vertex texture units (`RSX_BE_MAX_VERTEX_TEXTURES`).
pub const MAX_VERTEX_TEXTURES: usize = 4;
/// Vertex attributes (`RSX_DSP_NUM_VERTEX_ATTR`).
pub const MAX_VERTEX_ATTRIBUTES: usize = 16;

macro_rules! handle {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
        #[repr(transparent)]
        pub struct $name(pub NonZeroU32);

        impl $name {
            /// The handle for a C value. 0 means "none".
            pub const fn new(raw: u32) -> Option<Self> {
                match NonZeroU32::new(raw) {
                    Some(n) => Some(Self(n)),
                    None => None,
                }
            }
            /// The C value.
            pub const fn get(self) -> u32 {
                self.0.get()
            }
        }
    };
}
handle!(
    /// A texture a shader can sample.
    Texture
);
handle!(
    /// A colour target.
    ColorTarget
);
handle!(
    /// A depth target.
    DepthTarget
);
handle!(
    /// A pipeline.
    Pipeline
);

/// The C value of an optional handle: 0 for none.
pub(crate) fn raw_texture(t: Option<Texture>) -> u32 {
    t.map_or(0, Texture::get)
}

/// What the backend can do. The engine picks its fallbacks from this.
///
/// A flag that is off leaves the C callback NULL, which selects the engine's
/// fallback. That is not the same as a method that returns `None`: for
/// `color_snapshot` a `None` rejects the draw.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Caps {
    /// 3D textures. Off: only the first slice is used.
    pub volume_textures: bool,
    /// [`RenderBackend::write_color_target`].
    pub color_write: bool,
    /// [`Derive::ColorSnapshot`].
    pub color_snapshot: bool,
    /// [`Derive::DepthSnapshot`] with `into`.
    pub depth_snapshot_into: bool,
    /// [`Derive::DepthAsColor`].
    pub depth_as_color: bool,
    /// [`Derive::DepthPairAsColor`].
    pub depth_pair_as_color: bool,
    /// [`RenderBackend::read_depth`].
    pub depth_readback: bool,
    /// [`Clear`] with a rectangle.
    pub rect_clear: bool,
    /// [`DynamicState::depth_bounds`].
    pub depth_bounds: bool,
    /// [`DynamicState::blend_constant`].
    pub blend_constant: bool,
    /// [`DynamicState::depth_bias`].
    pub depth_bias: bool,
    /// An upload runs after every draw already handed over.
    pub ordered_uploads: bool,
    /// [`DisplaySync::Immediate`]. The C interface has no field for it.
    pub immediate_present: bool,
}

impl Caps {
    /// Everything on.
    pub const ALL: Self = Self {
        volume_textures: true,
        color_write: true,
        color_snapshot: true,
        depth_snapshot_into: true,
        depth_as_color: true,
        depth_pair_as_color: true,
        depth_readback: true,
        rect_clear: true,
        depth_bounds: true,
        blend_constant: true,
        depth_bias: true,
        ordered_uploads: true,
        immediate_present: true,
    };
}

/// Surface and texture formats (`rsx_be_format`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[repr(u32)]
#[allow(missing_docs)]
pub enum Format {
    /// Not a format. The engine passes it when it has none.
    #[default]
    None = 0,
    R8,
    R8G8,
    /// Always R, G, B, A byte order.
    R8G8B8A8,
    Bc1,
    Bc2,
    Bc3,
    R16,
    R16G16,
    R16G16F,
    R16G16B16A16F,
    R32F,
    R32G32B32A32F,
}

impl Format {
    /// All formats in C order.
    pub const ALL: [Self; 13] = [
        Self::None,
        Self::R8,
        Self::R8G8,
        Self::R8G8B8A8,
        Self::Bc1,
        Self::Bc2,
        Self::Bc3,
        Self::R16,
        Self::R16G16,
        Self::R16G16F,
        Self::R16G16B16A16F,
        Self::R32F,
        Self::R32G32B32A32F,
    ];

    /// The format for a C value.
    pub fn from_raw(raw: u32) -> Option<Self> {
        Self::ALL.get(usize::try_from(raw).ok()?).copied()
    }

    /// Bytes of one texel. 0 for block formats and [`Format::None`].
    pub const fn bytes_per_texel(self) -> u32 {
        match self {
            Self::None | Self::Bc1 | Self::Bc2 | Self::Bc3 => 0,
            Self::R8 => 1,
            Self::R8G8 | Self::R16 => 2,
            Self::R8G8B8A8 | Self::R16G16 | Self::R16G16F | Self::R32F => 4,
            Self::R16G16B16A16F => 8,
            Self::R32G32B32A32F => 16,
        }
    }

    /// Rows of data an image of height `h` has: rows of blocks for BC formats.
    pub const fn rows(self, h: u32) -> u32 {
        match self {
            Self::Bc1 | Self::Bc2 | Self::Bc3 => h.div_ceil(4),
            _ => h,
        }
    }
}

/// How the vertices form primitives (`rsx_topology`). Quads, fans and polygons
/// are already triangles when they arrive.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(u32)]
#[allow(missing_docs)]
pub enum Topology {
    Unsupported = 0,
    Points,
    Lines,
    LineStrip,
    Triangles,
    TriangleStrip,
}

impl Topology {
    /// The topology for a C value.
    pub const fn from_raw(raw: u32) -> Option<Self> {
        Some(match raw {
            0 => Self::Unsupported,
            1 => Self::Points,
            2 => Self::Lines,
            3 => Self::LineStrip,
            4 => Self::Triangles,
            5 => Self::TriangleStrip,
            _ => return None,
        })
    }
}

/// One unit's sampler (`rsx_be_sampler_desc`). Wrap fields hold the guest's
/// own codes 1 to 8.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[repr(C)]
#[allow(missing_docs)]
pub struct Sampler {
    pub min_linear: u8,
    pub mag_linear: u8,
    pub mip_linear: u8,
    pub mip_present: u8,
    pub wrap_s: u8,
    pub wrap_t: u8,
    pub wrap_r: u8,
    /// 0 transparent black, 1 opaque black, 2 opaque white, 3 clamp to edge.
    pub border: u8,
    pub min_lod: f32,
    pub max_lod: f32,
}

macro_rules! render_state {
    ($($(#[$doc:meta])* $field:ident),* $(,)?) => {
        /// The state a pipeline is built from (`rsx_be_render_state`), as the
        /// guest's own values. Every field is a `u32`; there is no padding.
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
        #[repr(C)]
        #[allow(missing_docs)]
        pub struct RenderState { $($(#[$doc])* pub $field: u32),* }

        impl RenderState {
            /// Field names in C order.
            pub const FIELDS: &'static [&'static str] = &[$(stringify!($field)),*];
            /// How many fields there are.
            pub const COUNT: usize = Self::FIELDS.len();

            /// The values in C order.
            pub fn to_words(&self) -> [u32; Self::COUNT] {
                [$(self.$field),*]
            }
            /// The state for values in C order.
            pub fn from_words(words: &[u32; Self::COUNT]) -> Self {
                let [$($field),*] = *words;
                Self { $($field),* }
            }
        }
    };
}
render_state! {
    alpha_test_enable, alpha_func,
    /// Lives in the fragment constants. Not part of a pipeline's identity.
    alpha_ref_raw,
    /// How `alpha_ref_raw` is read. Not part of a pipeline's identity.
    alpha_ref_format,
    blend_enable, sf_rgb, df_rgb, sf_a, df_a, eq_rgb, eq_a,
    depth_test, depth_write, depth_func,
    cull_enable, cull_face, front_face,
    color_mask,
    /// Targets 1 to 3: one nibble per target.
    color_mask_mrt,
    /// Targets 1 to 3: one bit per target.
    blend_mrt,
    rt_fp16,
    stencil_enable, stencil_two_sided,
    depth_bounds_test,
    depth_clamp,
    s_func, s_func_mask, s_write_mask, s_fail, s_zfail, s_zpass,
    bs_func, bs_fail, bs_zfail, bs_zpass,
}

/// Which attributes a vertex holds and where (`rsx_vertex_layout_plan`). Each
/// one is a float4.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(C)]
pub struct VertexLayout {
    /// One bit per attribute.
    pub mask: u32,
    /// Bytes of one vertex.
    pub stride: u32,
    /// How many entries of `attrs` count.
    pub count: u8,
    /// Attribute numbers, ascending.
    pub attrs: [u8; MAX_VERTEX_ATTRIBUTES],
    /// The slot of each attribute, or -1.
    pub slot_by_attr: [i8; MAX_VERTEX_ATTRIBUTES],
}

impl VertexLayout {
    /// The layout for a set of attributes, as `rsx_vertex_layout_plan_init`
    /// makes it.
    pub fn from_mask(mask: u32) -> Self {
        let mut plan = Self {
            mask: mask & 0xFFFF,
            stride: 0,
            count: 0,
            attrs: [0; MAX_VERTEX_ATTRIBUTES],
            slot_by_attr: [-1; MAX_VERTEX_ATTRIBUTES],
        };
        for attr in 0..16u8 {
            if plan.mask & (1 << attr) != 0 {
                plan.attrs[usize::from(plan.count)] = attr;
                plan.slot_by_attr[usize::from(attr)] = plan.count as i8;
                plan.count += 1;
            }
        }
        plan.stride = u32::from(plan.count) * 16;
        plan
    }
}

/// Rows of pixels in memory. The last row may be shorter than `row_bytes`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rows<'a> {
    /// The bytes.
    pub data: &'a [u8],
    /// From one row to the next.
    pub row_bytes: u32,
    /// How many rows. Rows of blocks for BC formats.
    pub rows: u32,
}

/// A rectangle in pixels.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[allow(missing_docs)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// The kind of a texture. The C interface has one call for each.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(missing_docs)]
pub enum TextureShape {
    /// A 2D texture with 1 face or a cube with 6.
    Flat { faces: u32 },
    /// A 3D texture. Needs [`Caps::volume_textures`].
    Volume { depth: u32 },
}

/// A texture to create.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(missing_docs)]
pub struct TextureDesc {
    pub format: Format,
    pub width: u32,
    pub height: u32,
    pub shape: TextureShape,
    pub mips: u32,
    /// The raw TEXTURE_CONTROL1 crossbar.
    pub remap: u32,
    /// The SET_TEXTURE_FORMAT byte `remap` is decoded against.
    pub rsx_format: u32,
}

/// The part of a texture an upload fills.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    /// A face of a flat texture. 0 for a plain 2D one.
    Face(u32),
    /// A slice of a 3D texture.
    Slice(u32),
}

/// One level of one face or slice.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(missing_docs)]
pub struct Upload<'a> {
    pub part: Part,
    pub mip: u32,
    pub width: u32,
    pub height: u32,
    pub rows: Rows<'a>,
}

/// A colour target to create.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(missing_docs)]
pub struct TargetDesc {
    pub format: Format,
    pub width: u32,
    pub height: u32,
}

/// A texture made from a target, in command order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(missing_docs)]
pub enum Derive {
    /// The target itself through a TEXTURE_CONTROL1 crossbar. No copy. Belongs
    /// to its target and is never released on its own.
    ColorView {
        /// A colour target, or a texture from [`Derive::ColorSnapshot`],
        /// [`Derive::DepthAsColor`] or [`Derive::DepthPairAsColor`]: the engine
        /// puts a unit's crossbar on those through the same call.
        src: ColorTarget,
        remap: u32,
        rsx_format: u32,
    },
    /// A copy of a colour target. `None` rejects the draw that wants it.
    ColorSnapshot { src: ColorTarget },
    /// A copy of a depth target, into an earlier copy if `into` names one.
    DepthSnapshot { src: DepthTarget, w: u32, h: u32, into: Option<Texture> },
    /// A depth target read as the colour format `rsx_format`.
    DepthAsColor { src: DepthTarget, w: u32, h: u32, rsx_format: u32 },
    /// The same for two targets, `below` starting at row `split`.
    DepthPairAsColor { src: DepthTarget, below: DepthTarget, split: u32, w: u32, h: u32, rsx_format: u32 },
}

/// A pipeline to build.
#[derive(Clone, Copy, PartialEq, Debug)]
#[allow(missing_docs)]
pub struct PipelineDesc<'a> {
    pub vs_hlsl: &'a CStr,
    pub ps_hlsl: &'a CStr,
    pub state: &'a RenderState,
    pub layout: &'a VertexLayout,
    pub stride: u32,
    pub target_format: Format,
    pub target_count: u32,
}

/// The polygon offset, in glPolygonOffset's terms.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[allow(missing_docs)]
pub struct DepthBias {
    pub slope: f32,
    pub units: f32,
    /// Bits of the guest's depth buffer, 16 or 24.
    pub depth_bits: u32,
}

/// State that is set per draw. An `Option` is `None` when the matching
/// [`Caps`] flag is off.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[allow(missing_docs)]
pub struct DynamicState {
    /// x, y, width, height.
    pub viewport: [f32; 4],
    pub scissor: Rect,
    pub stencil_ref: u32,
    /// Minimum and maximum.
    pub depth_bounds: Option<(f32, f32)>,
    /// R, G, B, A.
    pub blend_constant: Option<[f32; 4]>,
    pub depth_bias: Option<DepthBias>,
}

/// A unit, its texture and its sampler.
///
/// The texture is an `Option` because the engine does bind a unit without one:
/// the program reads it, but its bytes could not be resolved. The unit then
/// still wears its own sampler, and with it the border colour.
pub type TextureBinding = (u8, Option<Texture>, Sampler);

/// One draw with everything it needs. All slices end with the call.
#[derive(Clone, Copy, PartialEq, Debug)]
#[allow(missing_docs)]
pub struct DrawPacket<'a> {
    pub colors: &'a [ColorTarget],
    pub depth: Option<DepthTarget>,
    pub pipeline: Pipeline,
    pub vs_constants: &'a [u8],
    pub ps_constants: &'a [u8],
    /// By unit, ascending.
    pub textures: &'a [TextureBinding],
    /// By unit, ascending.
    pub vertex_textures: &'a [TextureBinding],
    pub dynamic: DynamicState,
    pub topology: Topology,
    pub vertices: &'a [u8],
    pub vertex_count: u32,
    pub stride: u32,
    pub indices: Option<&'a [u32]>,
}

/// A clear, ordered against draws. A rectangle needs [`Caps::rect_clear`];
/// a backend without it clears the whole target.
#[derive(Clone, Copy, PartialEq, Debug)]
#[allow(missing_docs)]
pub enum Clear {
    Color { target: ColorTarget, rgba: [f32; 4], rect: Option<Rect> },
    DepthStencil { target: DepthTarget, depth: Option<f32>, stencil: Option<u8>, rect: Option<Rect> },
}

/// Whether a present waits for the display.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum DisplaySync {
    /// 30 and 60.
    #[default]
    Vsync,
    /// 120 and uncapped.
    Immediate,
}

/// A picture to show.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(missing_docs)]
pub struct PresentInfo {
    pub target: ColorTarget,
    pub sync: DisplaySync,
    /// Counts presents, starting at 0.
    pub frame: u64,
}

/// Why the engine waits for the GPU.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(missing_docs)]
pub enum FlushReason {
    VertexRing,
    GuestReference,
    Shutdown,
    /// A value this crate does not know.
    Other(u32),
}

impl FlushReason {
    /// The reason for a C value.
    pub const fn from_raw(raw: u32) -> Self {
        match raw {
            0 => Self::VertexRing,
            1 => Self::GuestReference,
            2 => Self::Shutdown,
            n => Self::Other(n),
        }
    }
    /// The C value.
    pub const fn raw(self) -> u32 {
        match self {
            Self::VertexRing => 0,
            Self::GuestReference => 1,
            Self::Shutdown => 2,
            Self::Other(n) => n,
        }
    }
}

/// Running totals since the backend started.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[allow(missing_docs)]
pub struct FrameStats {
    pub gpu_wait_ns: u64,
    pub gpu_exec_ns: u64,
    pub commits: u64,
}

/// Generated in-between frames. Only macOS has them.
pub trait FrameGen {
    /// Whether they are on.
    fn enabled(&self) -> bool;
    /// Switches them.
    fn set_enabled(&mut self, on: bool);
}

/// A graphics backend. All calls come from the thread that drains the FIFO.
/// Dropping it is the shutdown.
pub trait RenderBackend: Send {
    /// Must not change while the backend lives.
    fn caps(&self) -> Caps;

    /// `None`: the engine draws without this texture.
    fn create_texture(&mut self, desc: &TextureDesc) -> Option<Texture>;
    /// Fills one level of one face or slice.
    fn upload_texture(&mut self, texture: Texture, part: &Upload<'_>);
    /// Also releases every derived texture except views.
    fn release_texture(&mut self, texture: Texture);

    /// `seed` holds R, G, B, A rows the guest put there before any draw.
    fn create_color_target(&mut self, desc: &TargetDesc, seed: Option<Rows<'_>>) -> Option<ColorTarget>;
    /// Writes R, G, B, A rows. Needs [`Caps::color_write`].
    fn write_color_target(&mut self, _target: ColorTarget, _rect: Rect, _rows: Rows<'_>) {}
    /// Its views end with it.
    fn release_color_target(&mut self, target: ColorTarget);
    /// One for each guest depth buffer.
    fn create_depth_target(&mut self, w: u32, h: u32) -> Option<DepthTarget>;
    /// Releases a depth target.
    fn release_depth_target(&mut self, target: DepthTarget);
    /// Makes a texture from a target, after every draw handed over so far.
    fn derive_texture(&mut self, from: &Derive) -> Option<Texture>;

    /// `None`: this pair cannot be built. The engine remembers that.
    fn create_pipeline(&mut self, desc: &PipelineDesc<'_>) -> Option<Pipeline>;
    /// Releases a pipeline.
    fn release_pipeline(&mut self, pipeline: Pipeline);
    /// False while an asynchronous build is still running.
    fn pipeline_ready(&self, _pipeline: Pipeline) -> bool {
        true
    }

    /// Copies what it needs; the packet ends with the call.
    fn draw(&mut self, packet: &DrawPacket<'_>);
    /// Clears a target.
    fn clear(&mut self, clear: &Clear);

    /// Returns after the GPU has finished everything handed over so far.
    fn submit_and_wait(&mut self, reason: FlushReason);
    /// Rows in the target's own format, `pitch` bytes apart. False: `out` is
    /// unchanged.
    fn read_color(&mut self, target: ColorTarget, rect: Rect, out: &mut [u8], pitch: u32) -> bool;
    /// `rect.w * rect.h` depths, no gaps. False: `out` is not to be used.
    fn read_depth(&mut self, _target: DepthTarget, _rect: Rect, _out: &mut [f32]) -> bool {
        false
    }
    /// Shows a target.
    fn present(&mut self, info: &PresentInfo);
    /// The size the targets are held at, in halves of the guest's: 2 is 1x. The
    /// engine only scales the pixel position in the programs with it. Constant
    /// within a frame.
    fn render_scale2(&self) -> u32 {
        2
    }

    /// Running totals.
    fn stats(&self) -> FrameStats {
        FrameStats::default()
    }
    /// `None` hides Smooth Motion in the menu.
    fn frame_gen(&mut self) -> Option<&mut dyn FrameGen> {
        None
    }
}

/// What a handle in a [`Ledger`] stands for.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
#[allow(missing_docs)]
pub enum HandleKind {
    Texture,
    ColorTarget,
    DepthTarget,
    Pipeline,
}

/// A breach of the ownership rules.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HandleError {
    /// Released, but not alive: released twice, or never created.
    NotAlive(HandleKind, u32),
    /// A view was released on its own.
    ViewReleased(u32),
    /// The backend gave out a handle that is still in use.
    ReusedAlive(HandleKind, u32),
    /// A call named a handle that is not alive.
    UsedAfterRelease(HandleKind, u32),
}

/// Who owns which handle, for tests and for hunting leaks.
#[derive(Debug, Default)]
pub struct Ledger {
    live: BTreeMap<(HandleKind, u32), ()>,
    /// View to source.
    views: BTreeMap<u32, u32>,
    released: BTreeMap<(HandleKind, u32), u32>,
    errors: Vec<HandleError>,
}

impl Ledger {
    fn create(&mut self, kind: HandleKind, raw: u32) {
        if self.live.insert((kind, raw), ()).is_some() {
            self.errors.push(HandleError::ReusedAlive(kind, raw));
        }
    }
    fn release(&mut self, kind: HandleKind, raw: u32) {
        if self.live.remove(&(kind, raw)).is_some() {
            *self.released.entry((kind, raw)).or_default() += 1;
            if matches!(kind, HandleKind::Texture | HandleKind::ColorTarget) {
                self.views.retain(|_, src| *src != raw);
            }
        } else if kind == HandleKind::Texture && self.views.contains_key(&raw) {
            self.errors.push(HandleError::ViewReleased(raw));
        } else {
            self.errors.push(HandleError::NotAlive(kind, raw));
        }
    }
    fn alive(&self, kind: HandleKind, raw: u32) -> bool {
        self.live.contains_key(&(kind, raw)) || (kind == HandleKind::Texture && self.views.contains_key(&raw))
    }
    fn used(&mut self, kind: HandleKind, raw: u32) {
        // A unit may sample a target directly, and a view may be taken of a
        // copy, so textures and colour targets stand in for each other.
        let other = match kind {
            HandleKind::Texture => HandleKind::ColorTarget,
            HandleKind::ColorTarget => HandleKind::Texture,
            k => k,
        };
        if !self.alive(kind, raw) && !self.alive(other, raw) {
            self.errors.push(HandleError::UsedAfterRelease(kind, raw));
        }
    }

    /// Handles nobody released yet. Views are not listed: they end with their
    /// target.
    pub fn leaks(&self) -> Vec<(HandleKind, u32)> {
        self.live.keys().copied().collect()
    }
    /// How often a handle was released.
    pub fn release_count(&self, kind: HandleKind, raw: u32) -> u32 {
        self.released.get(&(kind, raw)).copied().unwrap_or(0)
    }
    /// Every breach so far.
    pub fn errors(&self) -> &[HandleError] {
        &self.errors
    }
}

/// Passes everything on and keeps a [`Ledger`] of it.
pub struct Tracked<B> {
    inner: B,
    ledger: Arc<Mutex<Ledger>>,
}

impl<B: RenderBackend> Tracked<B> {
    /// Wraps a backend. The ledger outlives it, so leaks can be read after the
    /// shutdown.
    pub fn new(inner: B) -> (Self, Arc<Mutex<Ledger>>) {
        let ledger = Arc::new(Mutex::new(Ledger::default()));
        (Self { inner, ledger: Arc::clone(&ledger) }, ledger)
    }
    fn book(&self) -> MutexGuard<'_, Ledger> {
        self.ledger.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<B: RenderBackend> RenderBackend for Tracked<B> {
    fn caps(&self) -> Caps {
        self.inner.caps()
    }
    fn create_texture(&mut self, desc: &TextureDesc) -> Option<Texture> {
        let t = self.inner.create_texture(desc)?;
        self.book().create(HandleKind::Texture, t.get());
        Some(t)
    }
    fn upload_texture(&mut self, texture: Texture, part: &Upload<'_>) {
        self.book().used(HandleKind::Texture, texture.get());
        self.inner.upload_texture(texture, part);
    }
    fn release_texture(&mut self, texture: Texture) {
        self.book().release(HandleKind::Texture, texture.get());
        self.inner.release_texture(texture);
    }
    fn create_color_target(&mut self, desc: &TargetDesc, seed: Option<Rows<'_>>) -> Option<ColorTarget> {
        let t = self.inner.create_color_target(desc, seed)?;
        self.book().create(HandleKind::ColorTarget, t.get());
        Some(t)
    }
    fn write_color_target(&mut self, target: ColorTarget, rect: Rect, rows: Rows<'_>) {
        self.book().used(HandleKind::ColorTarget, target.get());
        self.inner.write_color_target(target, rect, rows);
    }
    fn release_color_target(&mut self, target: ColorTarget) {
        self.book().release(HandleKind::ColorTarget, target.get());
        self.inner.release_color_target(target);
    }
    fn create_depth_target(&mut self, w: u32, h: u32) -> Option<DepthTarget> {
        let t = self.inner.create_depth_target(w, h)?;
        self.book().create(HandleKind::DepthTarget, t.get());
        Some(t)
    }
    fn release_depth_target(&mut self, target: DepthTarget) {
        self.book().release(HandleKind::DepthTarget, target.get());
        self.inner.release_depth_target(target);
    }
    fn derive_texture(&mut self, from: &Derive) -> Option<Texture> {
        match *from {
            Derive::ColorView { src, .. } | Derive::ColorSnapshot { src } => {
                self.book().used(HandleKind::ColorTarget, src.get());
            }
            Derive::DepthSnapshot { src, into, .. } => {
                self.book().used(HandleKind::DepthTarget, src.get());
                if let Some(into) = into {
                    self.book().used(HandleKind::Texture, into.get());
                }
            }
            Derive::DepthAsColor { src, .. } => self.book().used(HandleKind::DepthTarget, src.get()),
            Derive::DepthPairAsColor { src, below, .. } => {
                self.book().used(HandleKind::DepthTarget, src.get());
                self.book().used(HandleKind::DepthTarget, below.get());
            }
        }
        let t = self.inner.derive_texture(from)?;
        let mut book = self.book();
        match *from {
            Derive::ColorView { src, .. } => {
                book.views.insert(t.get(), src.get());
            }
            // The same texture again, refilled: still one handle.
            Derive::DepthSnapshot { .. } if book.live.contains_key(&(HandleKind::Texture, t.get())) => {}
            _ => book.create(HandleKind::Texture, t.get()),
        }
        drop(book);
        Some(t)
    }
    fn create_pipeline(&mut self, desc: &PipelineDesc<'_>) -> Option<Pipeline> {
        let p = self.inner.create_pipeline(desc)?;
        self.book().create(HandleKind::Pipeline, p.get());
        Some(p)
    }
    fn release_pipeline(&mut self, pipeline: Pipeline) {
        self.book().release(HandleKind::Pipeline, pipeline.get());
        self.inner.release_pipeline(pipeline);
    }
    fn pipeline_ready(&self, pipeline: Pipeline) -> bool {
        self.inner.pipeline_ready(pipeline)
    }
    fn draw(&mut self, packet: &DrawPacket<'_>) {
        let mut book = self.book();
        for c in packet.colors {
            book.used(HandleKind::ColorTarget, c.get());
        }
        if let Some(d) = packet.depth {
            book.used(HandleKind::DepthTarget, d.get());
        }
        book.used(HandleKind::Pipeline, packet.pipeline.get());
        for t in packet.textures.iter().chain(packet.vertex_textures).filter_map(|b| b.1) {
            book.used(HandleKind::Texture, t.get());
        }
        drop(book);
        self.inner.draw(packet);
    }
    fn clear(&mut self, clear: &Clear) {
        match *clear {
            Clear::Color { target, .. } => self.book().used(HandleKind::ColorTarget, target.get()),
            Clear::DepthStencil { target, .. } => self.book().used(HandleKind::DepthTarget, target.get()),
        }
        self.inner.clear(clear);
    }
    fn submit_and_wait(&mut self, reason: FlushReason) {
        self.inner.submit_and_wait(reason);
    }
    fn read_color(&mut self, target: ColorTarget, rect: Rect, out: &mut [u8], pitch: u32) -> bool {
        self.book().used(HandleKind::ColorTarget, target.get());
        self.inner.read_color(target, rect, out, pitch)
    }
    fn read_depth(&mut self, target: DepthTarget, rect: Rect, out: &mut [f32]) -> bool {
        self.book().used(HandleKind::DepthTarget, target.get());
        self.inner.read_depth(target, rect, out)
    }
    fn present(&mut self, info: &PresentInfo) {
        self.book().used(HandleKind::ColorTarget, info.target.get());
        self.inner.present(info);
    }
    fn render_scale2(&self) -> u32 {
        self.inner.render_scale2()
    }
    fn stats(&self) -> FrameStats {
        self.inner.stats()
    }
    fn frame_gen(&mut self) -> Option<&mut dyn FrameGen> {
        self.inner.frame_gen()
    }
}
