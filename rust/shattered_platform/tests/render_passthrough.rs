//! C to Rust and back to C must change nothing: the backend behind the adapter
//! sees the same calls with the same bytes, and the engine gets the same answers.

// The `unsafe` in `c!` covers the arguments too. They are plain pointers.
#![allow(clippy::macro_metavars_in_unsafe)]

mod support;

use core::ffi::{c_int, c_void};
use core::ptr::null;
use shattered_platform::render::*;
use shattered_platform::render_ffi::*;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use support::{Call, Recorder};

const CALLBACKS: usize = 41;

fn pattern(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(37).wrapping_add(seed)).collect()
}

fn state() -> RenderState {
    RenderState::from_words(&core::array::from_fn(|i| 0x100 + i as u32))
}

fn samplers() -> [Sampler; MAX_TEXTURES] {
    core::array::from_fn(|i| {
        let n = i as u8 * 8;
        Sampler {
            min_linear: n + 1,
            mag_linear: n + 2,
            mip_linear: n + 3,
            mip_present: n + 4,
            wrap_s: n + 5,
            wrap_t: n + 6,
            wrap_r: n + 7,
            border: n + 8,
            min_lod: f32::from(n) + 0.25,
            max_lod: -f32::from(n),
        }
    })
}

/// Everything the engine can ask of a backend, with a different value in every
/// argument so that two swapped ones show. Returns the answers.
fn drive(t: &RsxDrawBackend) -> Vec<u8> {
    let mut answers: Vec<u8> = Vec::new();
    let mut say = |v: u32| {
        answers.extend(v.to_le_bytes());
        v
    };
    say(c!(t, init(1280, 720)) as u32);

    // Textures: plain, cube, block-compressed, volume.
    let texels = pattern(4096, 1);
    let src = texels.as_ptr().cast::<c_void>();
    let flat = say(c!(t, texture_create(3, 64, 32, 7, 1, 0xAAE4, 0x85)));
    let cube = say(c!(t, texture_create(4, 16, 16, 2, 6, 0xAA1B, 0x86)));
    c!(t, texture_upload(flat, 0, 2, 16, 8, src, 64, 8));
    c!(t, texture_upload(cube, 5, 1, 8, 9, src, 16, 3));
    let volume = say(c!(t, texture_create_3d(6, 32, 18, 4, 3, 0xAAE3, 0x88)));
    c!(t, texture_upload_3d(volume, 3, 1, 16, 9, src, 64));

    // Targets, with and without a first image. The last row ends early.
    let color = say(c!(t, color_target_create(3, 640, 360, null(), 0)));
    let seed = pattern(80 * 5 + 64, 9);
    let seeded = say(c!(t, color_target_create(3, 16, 6, seed.as_ptr().cast(), 80)));
    c!(t, color_target_write(color, 3, 4, 5, 6, seed.as_ptr().cast(), 28));
    let depth = say(c!(t, depth_target_create(640, 368)));
    let depth2 = say(c!(t, depth_target_create(641, 369)));

    // Textures made from targets.
    let view = say(c!(t, surface_view(color, 0xAAC6, 0xA5)));
    let copy = say(c!(t, color_snapshot(color)));
    let shot = say(c!(t, depth_snapshot(depth, 320, 184)));
    say(c!(t, depth_snapshot_into(depth, shot)));
    let conv = say(c!(t, depth_as_color(depth, 321, 185, 0x9F)));
    let pair = say(c!(t, depth_pair_as_color(depth, depth2, 180, 322, 186, 0x9E)));

    let (vs, ps) = (c"float4 vs() { return 1; } // \xE2\x9C\x93", c"float4 ps() { return 0; }");
    let (rs, layout) = (state(), VertexLayout::from_mask(0b1000_0000_0101));
    let pipeline = say(c!(t, pipeline_create(vs.as_ptr(), ps.as_ptr(), &raw const rs, &raw const layout, 64, 10, 2)));

    c!(t, clear_color(color, [0.0f32, -0.0, f32::NAN, f32::INFINITY].as_ptr()));
    c!(t, clear_color_rect(seeded, [0.1f32, 0.2, 0.3, 0.4].as_ptr(), 1, 2, 3, 4));
    c!(t, clear_depth_stencil(depth, 3, 1.0, 0x7F));
    c!(t, clear_depth_stencil(depth, 1, 0.5, 0));
    c!(t, clear_depth_stencil_rect(depth2, 2, 0.0, 0xFE, 5, 6, 7, 8));

    // Two draws: indexed with everything, then a plain one with less.
    let (vs_c, ps_c) = (pattern(8224, 3), pattern(128, 4));
    let smp = samplers();
    let mut units = [0xDEAD_BEEFu32; MAX_TEXTURES];
    for (unit, texture) in [(0, flat), (1, view), (4, 0), (5, copy), (9, conv), (15, pair)] {
        units[unit] = texture;
    }
    let vunits = [0xDEAD_BEEFu32, cube, 0xDEAD_BEEF, volume];
    let vertices = pattern(48 * 5, 7);
    let indices = [0u32, 1, 2, 2, 1, 4];
    for n in 0..2u32 {
        let full = n == 0;
        c!(t, bind_targets([color, seeded, 0, 0].as_ptr(), if full { 2 } else { 1 }, if full { depth } else { 0 }));
        c!(t, bind_pipeline(pipeline));
        c!(t, bind_vs_constants(vs_c.as_ptr().cast(), 8224));
        c!(t, bind_ps_constants(ps_c.as_ptr().cast(), if full { 128 } else { 16 }));
        c!(t, bind_textures(units.as_ptr(), smp.as_ptr(), if full { 0x8233 } else { 0 }));
        c!(t, bind_vertex_textures(vunits.as_ptr(), smp.as_ptr(), if full { 0b1010 } else { 0 }));
        c!(t, set_viewport(0.5, 1.5, 640.25, -360.75));
        c!(t, set_scissor(1 + n, 2, 3, 4));
        c!(t, set_stencil_ref(0x80 + n));
        c!(t, set_depth_bounds(0.125, 0.875));
        c!(t, set_blend_color([0.5f32, 0.6, 0.7, 0.8].as_ptr()));
        c!(t, set_depth_bias(-1.5, 2.5, 24 - 8 * n));
        let (i, ni) = if full { (indices.as_ptr(), 6) } else { (null(), 0) };
        c!(t, draw(4 + n, vertices.as_ptr().cast(), 5, 48, i, ni));
    }

    // Reading back: rows with a gap, whose bytes must stay as they were.
    let mut pixels = vec![0xEEu8; 24 * 4];
    c!(t, readback(color, 1, 2, 4, 4, pixels.as_mut_ptr().cast(), 24));
    let mut depths = vec![-7.0f32; 6 * 3];
    say(c!(t, depth_readback(depth, 9, 8, 5, 3, depths.as_mut_ptr(), 24)) as u32);
    let mut tight = vec![-7.0f32; 5 * 3];
    say(c!(t, depth_readback(depth, 9, 8, 5, 3, tight.as_mut_ptr(), 20)) as u32);

    for reason in 0..4 {
        c!(t, submit_and_wait(reason));
    }
    c!(t, present(color));
    c!(t, present(seeded));

    c!(t, pipeline_release(pipeline));
    for texture in [flat, cube, volume, copy, shot, conv, pair] {
        c!(t, texture_release(texture));
    }
    c!(t, color_target_release(color));
    c!(t, color_target_release(seeded));
    c!(t, depth_target_release(depth));
    c!(t, depth_target_release(depth2));
    c!(t, shutdown());

    answers.extend(pixels);
    answers.extend(depths.into_iter().chain(tight).flat_map(f32::to_le_bytes));
    answers
}

fn same(direct: &[Call], through: &[Call]) {
    for (i, (a, b)) in direct.iter().zip(through).enumerate() {
        assert_eq!(a, b, "call {i} differs");
    }
    assert_eq!(direct.len(), through.len());
}

#[test]
fn all_41_callbacks_arrive_byte_for_byte() {
    let (mut a, mut b) = (Recorder::new(), Recorder::new());
    let direct = drive(&a.table());
    // SAFETY: `b` outlives the table and is used on this thread only.
    let out = unsafe { ExportedBackend::passthrough(b.table(), BackendExtras::NONE) };
    let through = drive(&out.table());

    assert_eq!(out.dropped_draws(), 0);
    same(&a.calls, &b.calls);
    assert_eq!(direct, through);

    // The script is worth something only if it reaches every callback.
    let all: BTreeSet<_> = a.table().callbacks().into_iter().map(|(n, _)| n).collect();
    let seen: BTreeSet<_> = a.names().into_iter().collect();
    assert_eq!(all.len(), CALLBACKS);
    assert_eq!(seen, all);
}

#[test]
fn a_running_backend_can_be_exported_too() {
    let (mut a, mut b) = (Recorder::new(), Recorder::new());
    drive(&a.table());
    // SAFETY: as above.
    let inner = unsafe { CBackendAdapter::open(b.table(), BackendExtras::NONE, 1280, 720) }.expect("init");
    let out = export_rsx_draw_backend(Box::new(inner));
    drive(&out.table());
    same(&a.calls, &b.calls);
}

#[test]
fn the_c_functions_do_the_same() {
    let (mut a, mut b) = (Recorder::new(), Recorder::new());
    drive(&a.table());
    let inner = b.table();
    // SAFETY: valid pointers; the table is freed once, after its last use.
    unsafe {
        let t = shattered_render_passthrough(&raw const inner, null());
        drive(&*t);
        assert_eq!(shattered_render_dropped_draws(t), 0);
        shattered_render_free(t);
        shattered_render_free(null());
        assert!(shattered_render_passthrough(null(), null()).is_null());
        assert_eq!(shattered_render_dropped_draws(null()), 0);
    }
    same(&a.calls, &b.calls);
}

#[test]
fn the_render_scale_arrives_and_the_shortcuts_do_not() {
    let mut r = Recorder::new();
    let mut inner = r.table();
    // Never called: only whether they are there counts.
    unsafe extern "C" fn reserve(_: *mut c_void, _: u32, _: u32, _: *mut *mut u8, _: *mut *mut u16) -> c_int {
        1
    }
    inner.draw_reserve = Some(reserve);
    // SAFETY: as above.
    let out = unsafe { ExportedBackend::passthrough(inner, BackendExtras::NONE) };
    let t = out.table();
    assert!(t.draw_reserve.is_none() && t.draw_reserved.is_none() && t.bind_vs_constant_rows.is_none());
    c!(t, init(1, 1));
    assert_eq!(c!(t, render_scale2()), 3);
    c!(t, shutdown());

    inner.render_scale2 = None;
    // SAFETY: as above.
    let out = unsafe { ExportedBackend::passthrough(inner, BackendExtras::NONE) };
    assert!(out.table().render_scale2.is_none());
}

#[test]
fn what_the_round_trip_normalises() {
    // The two cases named at the top of render_ffi.rs, and nothing worse.
    let mut r = Recorder::new();
    // SAFETY: as above.
    let out = unsafe { ExportedBackend::passthrough(r.table(), BackendExtras::NONE) };
    let t = out.table();
    c!(t, init(1, 1));
    let depth = c!(t, depth_target_create(1, 1));
    c!(t, color_target_create(3, 4, 4, null(), 99));
    c!(t, clear_depth_stencil(depth, 1, 0.5, 0xFF));
    let last = |name| r.calls.iter().rfind(|c| c.name == name).expect(name).bytes.clone();
    assert_eq!(last("color_target_create")[13..], [0; 4]);
    assert_eq!(*last("clear_depth_stencil").last().expect("bytes"), 0);
}

#[test]
fn the_engine_may_run_twice() {
    let mut r = Recorder::new();
    // SAFETY: as above.
    let out = unsafe { ExportedBackend::passthrough(r.table(), BackendExtras::NONE) };
    let first = drive(&out.table());
    let calls = r.calls.len();
    assert_eq!(first.len(), drive(&out.table()).len());
    assert_eq!(r.calls.len(), 2 * calls);
    drop(out);
    assert_eq!(r.count("shutdown"), 2, "the engine has shut it down already");
}

#[test]
fn a_backend_that_is_not_shut_down_is_on_free() {
    let mut r = Recorder::new();
    // SAFETY: as above.
    let out = unsafe { ExportedBackend::passthrough(r.table(), BackendExtras::NONE) };
    c!(out.table(), init(1, 1));
    drop(out);
    assert_eq!(r.names(), ["init", "shutdown"]);
}

#[test]
fn a_failed_init_is_passed_on_and_later_calls_do_nothing() {
    let mut r = Recorder::new();
    r.init_result = 5;
    // SAFETY: as above.
    let out = unsafe { ExportedBackend::passthrough(r.table(), BackendExtras::NONE) };
    let t = out.table();
    assert_ne!(c!(t, init(1, 1)), 0);
    assert_eq!(c!(t, texture_create(3, 1, 1, 1, 1, 0, 0)), 0);
    c!(t, shutdown());
    drop(out);
    assert_eq!(r.names(), ["init"], "a backend that did not start is not shut down");
}

#[test]
fn display_sync_and_extras() {
    let mut r = Recorder::new();
    let (table, extras) = (r.table(), r.extras());
    // SAFETY: as above.
    let mut out = unsafe { ExportedBackend::passthrough(table, extras) };
    let t = out.table();
    c!(t, init(1, 1));
    let color = c!(t, color_target_create(3, 4, 4, null(), 0));
    c!(t, present(color)); // starts with vsync: nothing to change
    out.set_display_sync(DisplaySync::Immediate);
    c!(t, present(color));
    c!(t, present(color));
    out.set_display_sync(DisplaySync::Vsync);
    c!(t, present(color));
    let of = |r: &Recorder| r.names().into_iter().filter(|n| *n == "present" || *n == "set_display_sync").collect::<Vec<_>>();
    assert_eq!(of(&r), ["present", "set_display_sync", "present", "present", "set_display_sync", "present"]);
    let modes: Vec<_> = r.calls.iter().filter(|c| c.name == "set_display_sync").map(|c| c.bytes[0]).collect();
    assert_eq!(modes, [0, 1]);
    drop(out);

    // SAFETY: as above.
    let mut b = unsafe { CBackendAdapter::open(table, extras, 1, 1) }.expect("init");
    assert!(b.caps().immediate_present);
    assert_eq!(b.stats(), FrameStats { gpu_wait_ns: 11, gpu_exec_ns: 22, commits: 33 });
    let gen_ = b.frame_gen().expect("frame generation");
    assert!(gen_.enabled());
    gen_.set_enabled(false);
    assert_eq!(r.calls.last().map(|c| (c.name, c.bytes[0])), Some(("frame_gen_set", 0)));
    drop(b);
    // SAFETY: as above.
    let mut plain = unsafe { CBackendAdapter::open(table, BackendExtras::NONE, 1, 1) }.expect("init");
    assert!(plain.frame_gen().is_none() && !plain.caps().immediate_present);
    assert_eq!(plain.stats(), FrameStats::default());
}

/// What a Rust backend was handed: the call, the bytes of the slice, the rows.
type Seen = Arc<Mutex<Vec<(&'static str, usize, u32)>>>;

/// Panics wherever it is told to, and notes how long its slices are.
struct Bomb(&'static str, Seen);
impl Bomb {
    fn see(&self, call: &'static str, bytes: usize, rows: u32) {
        self.1.lock().expect("list").push((call, bytes, rows));
    }
    fn hit(&self, name: &str) {
        assert!(self.0 != name, "planted");
    }
}
impl RenderBackend for Bomb {
    fn caps(&self) -> Caps {
        Caps { volume_textures: true, color_write: true, ..Caps::default() }
    }
    fn create_texture(&mut self, _: &TextureDesc) -> Option<Texture> {
        self.hit("texture");
        Texture::new(1)
    }
    fn upload_texture(&mut self, _: Texture, u: &Upload<'_>) {
        self.see("upload", u.rows.data.len(), u.rows.rows);
    }
    fn release_texture(&mut self, _: Texture) {}
    fn write_color_target(&mut self, _: ColorTarget, _: Rect, r: Rows<'_>) {
        self.see("write", r.data.len(), r.rows);
    }
    fn create_color_target(&mut self, _: &TargetDesc, seed: Option<Rows<'_>>) -> Option<ColorTarget> {
        if let Some(r) = seed {
            self.see("seed", r.data.len(), r.rows);
        }
        ColorTarget::new(2)
    }
    fn release_color_target(&mut self, _: ColorTarget) {}
    fn create_depth_target(&mut self, _: u32, _: u32) -> Option<DepthTarget> {
        None
    }
    fn release_depth_target(&mut self, _: DepthTarget) {}
    fn derive_texture(&mut self, _: &Derive) -> Option<Texture> {
        None
    }
    fn create_pipeline(&mut self, _: &PipelineDesc<'_>) -> Option<Pipeline> {
        Pipeline::new(3)
    }
    fn release_pipeline(&mut self, _: Pipeline) {}
    fn draw(&mut self, _: &DrawPacket<'_>) {
        self.hit("draw");
    }
    fn clear(&mut self, _: &Clear) {}
    fn submit_and_wait(&mut self, _: FlushReason) {}
    fn read_color(&mut self, _: ColorTarget, r: Rect, out: &mut [u8], _: u32) -> bool {
        self.see("read", out.len(), r.h);
        false
    }
    fn present(&mut self, _: &PresentInfo) {}
}
impl Drop for Bomb {
    fn drop(&mut self) {
        self.hit("drop");
    }
}

#[test]
fn no_panic_reaches_c() {
    let out = export_rsx_draw_backend(Box::new(Bomb("texture", Seen::default())));
    assert_eq!(c!(out.table(), texture_create(3, 1, 1, 1, 1, 0, 0)), 0);
    assert_eq!(c!(out.table(), color_target_create(3, 1, 1, null(), 0)), 2, "it goes on");

    let out = export_rsx_draw_backend(Box::new(Bomb("draw", Seen::default())));
    let t = out.table();
    draw_once(&t);
    assert_eq!(out.dropped_draws(), 1);

    let out = export_rsx_draw_backend(Box::new(Bomb("drop", Seen::default())));
    c!(out.table(), shutdown());
}

/// C passes a pointer; Rust gets a slice. It must hold what C promises and not a
/// byte more: the last row of an image may end with its last texel.
#[test]
fn slices_are_exactly_as_long_as_the_data() {
    let seen = Seen::default();
    let out = export_rsx_draw_backend(Box::new(Bomb("", Arc::clone(&seen))));
    let t = out.table();
    let mut bytes = [0u8; 1024];
    let src = bytes.as_ptr().cast::<c_void>();
    c!(t, texture_upload(1, 0, 0, 16, 9, src, 64, 3)); // rows as C counts them
    // 9 texels are 3 rows of blocks in BC3, 9 rows in R8, and 4 are 1 and 4.
    for (format, height) in [(6, 9), (1, 9), (4, 4), (5, 1), (3, 4)] {
        let v = c!(t, texture_create_3d(format, 16, height, 2, 1, 0, 0));
        c!(t, texture_upload_3d(v, 1, 0, 16, height, src, 32));
    }
    c!(t, texture_upload_3d(77, 1, 0, 16, 4, src, 32)); // never created
    c!(t, color_target_create(3, 16, 6, src, 80));
    c!(t, color_target_write(2, 0, 0, 5, 6, src, 28));
    c!(t, color_target_create(11, 8, 8, null(), 0)); // R16G16B16A16F
    c!(t, readback(2, 0, 0, 4, 3, bytes.as_mut_ptr().cast(), 40));
    let want = [
        ("upload", 192, 3),
        ("upload", 96, 3),
        ("upload", 288, 9),
        ("upload", 32, 1),
        ("upload", 32, 1),
        ("upload", 128, 4),
        ("seed", 80 * 5 + 64, 6),
        ("write", 28 * 5 + 20, 6),
        ("read", 40 * 2 + 16, 3),
    ];
    assert_eq!(*seen.lock().expect("list"), want);
}

fn draw_once(t: &RsxDrawBackend) {
    let zeros = [0u8; 64];
    let smp = samplers();
    c!(t, bind_targets([2u32, 0, 0, 0].as_ptr(), 1, 0));
    c!(t, bind_pipeline(3));
    c!(t, bind_vs_constants(zeros.as_ptr().cast(), 16));
    c!(t, bind_ps_constants(zeros.as_ptr().cast(), 16));
    c!(t, bind_textures([0u32; 16].as_ptr(), smp.as_ptr(), 0));
    c!(t, draw(4, zeros.as_ptr().cast(), 3, 16, null(), 0));
}

#[test]
fn an_incomplete_draw_is_counted_and_not_guessed() {
    let mut r = Recorder::new();
    // SAFETY: as above.
    let out = unsafe { ExportedBackend::passthrough(r.table(), BackendExtras::NONE) };
    let t = out.table();
    c!(t, init(1, 1));
    draw_once(&t);
    assert_eq!((r.count("draw"), out.dropped_draws()), (1, 0));
    // The constants belong to the draw before and may be gone.
    c!(t, draw(4, [0u8; 48].as_ptr().cast(), 3, 16, null(), 0));
    assert_eq!((r.count("draw"), out.dropped_draws()), (1, 1));
    // Five targets, and a topology that does not exist.
    c!(t, bind_vs_constants([0u8; 16].as_ptr().cast(), 16));
    c!(t, bind_ps_constants([0u8; 16].as_ptr().cast(), 16));
    c!(t, draw(6, [0u8; 48].as_ptr().cast(), 3, 16, null(), 0));
    assert_eq!((r.count("draw"), out.dropped_draws()), (1, 2));
}

#[test]
fn handle_zero_is_never_passed_on() {
    let mut r = Recorder::new();
    // SAFETY: as above.
    let out = unsafe { ExportedBackend::passthrough(r.table(), BackendExtras::NONE) };
    let t = out.table();
    c!(t, init(1, 1));
    c!(t, texture_release(0));
    c!(t, color_target_release(0));
    c!(t, depth_target_release(0));
    c!(t, pipeline_release(0));
    c!(t, present(0));
    assert_eq!(c!(t, color_snapshot(0)), 0);
    assert_eq!(c!(t, texture_create(13, 1, 1, 1, 1, 0, 0)), 0, "an unknown format");
    let mut out4 = [0f32; 4];
    assert_eq!(c!(t, depth_readback(0, 0, 0, 2, 2, out4.as_mut_ptr(), 8)), -1);
    assert_eq!(r.names(), ["init"]);
}
