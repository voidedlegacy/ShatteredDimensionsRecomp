//! What happens when a backend cannot do something, and who owns which handle.
//!
//! `Engine` below makes the same choices as `rsx_draw_engine.c`: for each
//! optional callback it takes the path that file takes when the pointer is NULL.

// The `unsafe` in `c!` covers the arguments too. They are plain pointers.
#![allow(clippy::macro_metavars_in_unsafe)]

mod support;

use core::ptr::null;
use shattered_platform::render::*;
use shattered_platform::render_ffi::*;
use std::sync::{Arc, Mutex};
use support::Recorder;

/// A flag, the callbacks it stands for, and a call that only the engine's
/// fallback makes ("" when the fallback is to leave something out).
type Flag = (&'static str, fn(&mut Caps) -> &mut bool, &'static [&'static str], &'static str);

const FLAGS: [Flag; 12] = [
    ("volume_textures", |c| &mut c.volume_textures, &["texture_create_3d", "texture_upload_3d"], ""),
    ("color_write", |c| &mut c.color_write, &["color_target_write"], ""),
    ("color_snapshot", |c| &mut c.color_snapshot, &["color_snapshot"], ""),
    ("depth_snapshot_into", |c| &mut c.depth_snapshot_into, &["depth_snapshot_into"], ""),
    ("depth_as_color", |c| &mut c.depth_as_color, &["depth_as_color"], "depth_readback"),
    ("depth_pair_as_color", |c| &mut c.depth_pair_as_color, &["depth_pair_as_color"], "depth_readback"),
    ("depth_readback", |c| &mut c.depth_readback, &["depth_readback"], ""),
    ("rect_clear", |c| &mut c.rect_clear, &["clear_color_rect", "clear_depth_stencil_rect"], "clear_color"),
    ("depth_bounds", |c| &mut c.depth_bounds, &["set_depth_bounds"], "depth_snapshot"),
    ("blend_constant", |c| &mut c.blend_constant, &["set_blend_color"], ""),
    ("depth_bias", |c| &mut c.depth_bias, &["set_depth_bias"], ""),
    ("ordered_uploads", |c| &mut c.ordered_uploads, &[], ""),
];

/// Draws in one frame of the model.
const DRAWS: usize = 6;

struct Engine {
    t: RsxDrawBackend,
    color: u32,
    depth: [u32; 2],
    pipeline: u32,
    /// Textures to release at shutdown.
    owned: Vec<u32>,
    animated: u32,
    bounds_copy: u32,
    feedback: u32,
    rejected: usize,
}

impl Engine {
    fn start(t: RsxDrawBackend) -> Self {
        assert_eq!(c!(t, init(64, 64)), 0);
        let (rs, layout) = (RenderState::default(), VertexLayout::from_mask(1));
        Self {
            t,
            color: c!(t, color_target_create(3, 64, 64, null(), 0)),
            depth: [c!(t, depth_target_create(64, 64)), c!(t, depth_target_create(64, 64))],
            pipeline: c!(t, pipeline_create(c"v".as_ptr(), c"p".as_ptr(), &raw const rs, &raw const layout, 16, 3, 1)),
            owned: Vec::new(),
            animated: 0,
            bounds_copy: 0,
            feedback: 0,
            rejected: 0,
        }
    }

    fn guest_texture(&mut self) -> u32 {
        let t = c!(self.t, texture_create(3, 4, 4, 1, 1, 0xAAE4, 0x85));
        c!(self.t, texture_upload(t, 0, 0, 4, 4, [7u8; 64].as_ptr().cast(), 16, 4));
        self.owned.push(t);
        t
    }

    fn draw(&mut self, texture: u32) {
        let (t, zeros) = (self.t, [0u8; 64]);
        let mut units = [0u32; 16];
        units[0] = texture;
        let smp = [Sampler::default(); 16];
        c!(t, bind_targets([self.color].as_ptr(), 1, self.depth[0]));
        c!(t, bind_pipeline(self.pipeline));
        c!(t, bind_vs_constants(zeros.as_ptr().cast(), 64));
        c!(t, bind_ps_constants(zeros.as_ptr().cast(), 64));
        c!(t, bind_textures(units.as_ptr(), smp.as_ptr(), 1));
        c!(t, bind_vertex_textures(units.as_ptr(), smp.as_ptr(), 0));
        c!(t, set_viewport(0.0, 0.0, 64.0, 64.0));
        c!(t, set_scissor(0, 0, 64, 64));
        c!(t, set_stencil_ref(1));
        if t.set_depth_bounds.is_some() {
            c!(t, set_depth_bounds(0.25, 0.75));
        }
        if t.set_blend_color.is_some() {
            c!(t, set_blend_color([0.5f32; 4].as_ptr()));
        }
        if t.set_depth_bias.is_some() {
            c!(t, set_depth_bias(1.0, 2.0, 24));
        }
        c!(t, draw(4, zeros.as_ptr().cast(), 3, 16, null(), 0));
    }

    /// `eng_zdepth_to_guest`: the depth goes through guest memory.
    fn depth_through_guest(&mut self) -> u32 {
        if self.t.depth_readback.is_none() {
            return 0; // the unit is bound without a texture
        }
        let mut rows = vec![0f32; 64 * 64];
        c!(self.t, submit_and_wait(1));
        assert_eq!(c!(self.t, depth_readback(self.depth[0], 0, 0, 64, 64, rows.as_mut_ptr(), 256)), 0);
        self.guest_texture()
    }

    fn frame(&mut self) {
        let t = self.t;
        let one = [1.0f32; 4];
        if t.clear_color_rect.is_some() {
            c!(t, clear_color_rect(self.color, one.as_ptr(), 1, 1, 8, 8));
        } else {
            c!(t, clear_color(self.color, one.as_ptr()));
        }
        if t.clear_depth_stencil_rect.is_some() {
            c!(t, clear_depth_stencil_rect(self.depth[0], 3, 1.0, 0, 1, 1, 8, 8));
        } else {
            c!(t, clear_depth_stencil(self.depth[0], 3, 1.0, 0));
        }
        if t.color_target_write.is_some() {
            c!(t, color_target_write(self.color, 0, 0, 2, 2, [1u8; 16].as_ptr().cast(), 8));
        }

        // 1. A 3D texture, or its first slice.
        let volume = if t.texture_create_3d.is_some() && t.texture_upload_3d.is_some() {
            let v = c!(t, texture_create_3d(3, 4, 4, 2, 1, 0xAAE4, 0x85));
            for z in 0..2 {
                c!(t, texture_upload_3d(v, z, 0, 4, 4, [z as u8; 64].as_ptr().cast(), 16));
            }
            self.owned.push(v);
            v
        } else {
            self.guest_texture()
        };
        self.draw(volume);

        // 2. A target that samples itself.
        if t.color_snapshot.is_some() {
            let copy = c!(t, color_snapshot(self.color));
            if copy == 0 {
                self.rejected += 1; // this draw only
            } else {
                if self.feedback != 0 {
                    c!(t, texture_release(self.feedback));
                }
                self.feedback = copy;
                let view = c!(t, surface_view(copy, 0xAAE4, 0x85));
                self.draw(view);
            }
        } else {
            let stale = self.guest_texture();
            self.draw(stale);
        }

        // 3 and 4. Depth as colour, from one target and from two.
        for pair in [false, true] {
            let conv = match (pair, t.depth_as_color.is_some(), t.depth_pair_as_color.is_some()) {
                (false, true, _) => c!(t, depth_as_color(self.depth[0], 64, 64, 0x85)),
                (true, _, true) => c!(t, depth_pair_as_color(self.depth[0], self.depth[1], 32, 64, 64, 0x85)),
                _ => 0,
            };
            let texture = if conv == 0 {
                self.depth_through_guest()
            } else {
                self.owned.push(conv);
                conv
            };
            self.draw(texture);
        }

        // 5. A texture whose bytes changed.
        if t.texture_upload_ordered != 0 && self.animated != 0 {
            c!(t, texture_upload(self.animated, 0, 0, 4, 4, [9u8; 64].as_ptr().cast(), 16, 4));
        } else {
            self.animated = self.guest_texture();
        }
        self.draw(self.animated);

        // 6. The depth bounds test, or a copy of the depth and a changed shader
        // (`eng_depth_bounds_prepare`).
        if t.set_depth_bounds.is_none() {
            let old = self.bounds_copy;
            let mut copy = 0;
            if old != 0 && t.depth_snapshot_into.is_some() {
                copy = c!(t, depth_snapshot_into(self.depth[0], old));
            }
            if copy == 0 {
                copy = c!(t, depth_snapshot(self.depth[0], 64, 64));
            }
            if old != 0 && old != copy {
                c!(t, texture_release(old));
            }
            self.bounds_copy = copy;
        }
        self.draw(self.bounds_copy);
        c!(t, present(self.color));
    }

    fn stop(mut self) -> usize {
        let t = self.t;
        c!(t, submit_and_wait(2));
        self.owned.extend([self.bounds_copy, self.feedback]);
        for texture in self.owned.iter().filter(|h| **h != 0) {
            c!(t, texture_release(*texture));
        }
        c!(t, pipeline_release(self.pipeline));
        c!(t, color_target_release(self.color));
        for d in self.depth {
            c!(t, depth_target_release(d));
        }
        c!(t, shutdown());
        self.rejected
    }
}

/// Reports other abilities than the backend has.
struct Masked<B>(B, Caps);
impl<B: RenderBackend> RenderBackend for Masked<B> {
    fn caps(&self) -> Caps {
        self.1
    }
    fn create_texture(&mut self, d: &TextureDesc) -> Option<Texture> {
        self.0.create_texture(d)
    }
    fn upload_texture(&mut self, t: Texture, u: &Upload<'_>) {
        self.0.upload_texture(t, u);
    }
    fn release_texture(&mut self, t: Texture) {
        self.0.release_texture(t);
    }
    fn create_color_target(&mut self, d: &TargetDesc, s: Option<Rows<'_>>) -> Option<ColorTarget> {
        self.0.create_color_target(d, s)
    }
    fn write_color_target(&mut self, t: ColorTarget, r: Rect, rows: Rows<'_>) {
        self.0.write_color_target(t, r, rows);
    }
    fn release_color_target(&mut self, t: ColorTarget) {
        self.0.release_color_target(t);
    }
    fn create_depth_target(&mut self, w: u32, h: u32) -> Option<DepthTarget> {
        self.0.create_depth_target(w, h)
    }
    fn release_depth_target(&mut self, t: DepthTarget) {
        self.0.release_depth_target(t);
    }
    fn derive_texture(&mut self, d: &Derive) -> Option<Texture> {
        self.0.derive_texture(d)
    }
    fn create_pipeline(&mut self, d: &PipelineDesc<'_>) -> Option<Pipeline> {
        self.0.create_pipeline(d)
    }
    fn release_pipeline(&mut self, p: Pipeline) {
        self.0.release_pipeline(p);
    }
    fn draw(&mut self, p: &DrawPacket<'_>) {
        let (c, d) = (self.1, p.dynamic);
        assert_eq!(d.depth_bounds.is_some(), c.depth_bounds, "None exactly when the flag is off");
        assert_eq!(d.blend_constant.is_some(), c.blend_constant);
        assert_eq!(d.depth_bias.is_some(), c.depth_bias);
        self.0.draw(p);
    }
    fn clear(&mut self, c: &Clear) {
        self.0.clear(c);
    }
    fn submit_and_wait(&mut self, r: FlushReason) {
        self.0.submit_and_wait(r);
    }
    fn read_color(&mut self, t: ColorTarget, r: Rect, out: &mut [u8], pitch: u32) -> bool {
        self.0.read_color(t, r, out, pitch)
    }
    fn read_depth(&mut self, t: DepthTarget, r: Rect, out: &mut [f32]) -> bool {
        self.0.read_depth(t, r, out)
    }
    fn present(&mut self, i: &PresentInfo) {
        self.0.present(i);
    }
}

/// All that the C interface can say.
const ALL: Caps = Caps { immediate_present: false, ..Caps::ALL };

/// Exports the recorder through Rust with these abilities and a ledger.
fn export(r: &mut Recorder, caps: Caps) -> (ExportedBackend, Arc<Mutex<Ledger>>) {
    // SAFETY: the tests keep the recorder until the table is gone.
    let inner = unsafe { CBackendAdapter::open(r.table(), BackendExtras::NONE, 1, 1) }.expect("init");
    let (tracked, ledger) = Tracked::new(inner);
    (export_rsx_draw_backend(Box::new(Masked(tracked, caps))), ledger)
}

fn missing(t: &RsxDrawBackend) -> Vec<&'static str> {
    t.callbacks().into_iter().filter(|(_, there)| !there).map(|(n, _)| n).collect()
}

fn assert_sound(ledger: &Mutex<Ledger>, what: &str) {
    let l = ledger.lock().expect("ledger");
    assert_eq!(l.errors(), [], "{what}");
    assert_eq!(l.leaks(), [], "{what}");
}

fn check_run(r: &Recorder, out: &ExportedBackend, frames: usize, flag: &Flag) {
    let (name, _, callbacks, fallback) = flag;
    assert_eq!(r.count("draw"), frames * DRAWS, "{name}: a draw was lost");
    assert_eq!(out.dropped_draws(), 0, "{name}");
    for c in *callbacks {
        assert_eq!(r.count(c), 0, "{name}: {c} was called although it is off");
    }
    if !fallback.is_empty() {
        assert!(r.count(fallback) > 0, "{name}: the fallback {fallback} was not taken");
    }
}

#[test]
fn every_flag_off_one_by_one() {
    for flag in &FLAGS {
        let (name, field, callbacks, _) = flag;
        let mut r = Recorder::new();
        let mut caps = ALL;
        *field(&mut caps) = false;
        let (out, ledger) = export(&mut r, caps);
        let t = out.table();
        assert_eq!(missing(&t), *callbacks, "{name}: exactly these are NULL");
        assert_eq!(t.texture_upload_ordered, i32::from(caps.ordered_uploads), "{name}");
        assert_eq!(t.caps(), caps, "{name}: the table says the same as the flags");
        let mut e = Engine::start(t);
        (0..3).for_each(|_| e.frame());
        assert_eq!(e.stop(), 0, "{name}");
        check_run(&r, &out, 3, flag);
        assert_sound(&ledger, name);
    }
}

#[test]
fn a_callback_the_c_backend_lacks_is_missing_after_the_round_trip() {
    for flag in &FLAGS {
        let (name, _, callbacks, _) = flag;
        let mut r = Recorder::new();
        let mut inner = r.table();
        match *name {
            "volume_textures" => (inner.texture_create_3d, inner.texture_upload_3d) = (None, None),
            "color_write" => inner.color_target_write = None,
            "color_snapshot" => inner.color_snapshot = None,
            "depth_snapshot_into" => inner.depth_snapshot_into = None,
            "depth_as_color" => inner.depth_as_color = None,
            "depth_pair_as_color" => inner.depth_pair_as_color = None,
            "depth_readback" => inner.depth_readback = None,
            "rect_clear" => (inner.clear_color_rect, inner.clear_depth_stencil_rect) = (None, None),
            "depth_bounds" => inner.set_depth_bounds = None,
            "blend_constant" => inner.set_blend_color = None,
            "depth_bias" => inner.set_depth_bias = None,
            "ordered_uploads" => inner.texture_upload_ordered = 0,
            other => panic!("{other}"),
        }
        // SAFETY: `r` outlives the table.
        let out = unsafe { ExportedBackend::passthrough(inner, BackendExtras::NONE) };
        let t = out.table();
        assert_eq!(missing(&t), *callbacks, "{name}");
        assert_eq!((t.caps(), t.texture_upload_ordered), (inner.caps(), inner.texture_upload_ordered), "{name}");
        let mut e = Engine::start(t);
        (0..3).for_each(|_| e.frame());
        assert_eq!(e.stop(), 0);
        check_run(&r, &out, 3, flag);
    }
}

#[test]
fn half_a_pair_stays_half_a_pair() {
    // The engine asks for each of the two rectangle clears on its own.
    let mut r = Recorder::new();
    let mut inner = r.table();
    inner.clear_depth_stencil_rect = None;
    inner.surface_view = None;
    // SAFETY: `r` outlives the table.
    let out = unsafe { ExportedBackend::passthrough(inner, BackendExtras::NONE) };
    assert_eq!(missing(&out.table()), ["surface_view", "clear_depth_stencil_rect"]);
}

#[test]
fn all_flags_on_and_all_off() {
    for (caps, gone) in [(ALL, 0), (Caps::default(), 13)] {
        let mut r = Recorder::new();
        let (out, ledger) = export(&mut r, caps);
        assert_eq!(missing(&out.table()).len(), gone);
        let mut e = Engine::start(out.table());
        (0..3).for_each(|_| e.frame());
        assert_eq!(e.stop(), 0);
        assert_eq!((r.count("draw"), out.dropped_draws()), (3 * DRAWS, 0));
        assert_sound(&ledger, "all or none");
    }
}

#[test]
fn a_table_that_promises_something_else_does_not_start() {
    let mut r = Recorder::new();
    let mut opened = 0;
    let (table, wrong) = (r.table(), Caps { depth_bias: false, ..ALL });
    let out = ExportedBackend::lazy(
        wrong,
        Box::new(move |w, h| {
            opened += 1;
            assert_eq!(opened, 1);
            // SAFETY: `r` outlives the table.
            unsafe { CBackendAdapter::open(table, BackendExtras::NONE, w, h) }.ok().map(|b| Box::new(b) as _)
        }),
    );
    assert_ne!(c!(out.table(), init(1, 1)), 0);
    drop(out);
    assert_eq!(r.names(), ["init", "shutdown"]);
}

/// 0 and NULL are two answers: 0 rejects the draw, NULL selects the fallback.
#[test]
fn a_failed_color_snapshot_drops_exactly_that_draw() {
    let mut failing = Recorder::new();
    failing.fail.insert("color_snapshot");
    let (out, ledger) = export(&mut failing, ALL);
    assert!(out.table().color_snapshot.is_some(), "a failure must not look like a missing callback");
    let mut e = Engine::start(out.table());
    (0..3).for_each(|_| e.frame());
    assert_eq!(e.stop(), 3, "one draw in each frame");
    assert_eq!((failing.count("draw"), out.dropped_draws()), (3 * (DRAWS - 1), 0));
    assert_eq!((failing.count("color_snapshot"), failing.count("present")), (3, 3));
    assert_sound(&ledger, "failed");

    let mut without = Recorder::new();
    let (out, _) = export(&mut without, Caps { color_snapshot: false, ..ALL });
    assert!(out.table().color_snapshot.is_none());
    let mut e = Engine::start(out.table());
    (0..3).for_each(|_| e.frame());
    assert_eq!(e.stop(), 0);
    assert_eq!(without.count("draw"), 3 * DRAWS);
}

#[test]
fn the_same_depth_copy_again_is_released_once() {
    // Metal refills the copy the engine names; Vulkan has one for each target.
    for (into, in_place) in [(true, false), (false, true), (true, true), (false, false)] {
        let what = format!("into {into}, in place {in_place}");
        let mut r = Recorder::new();
        r.snapshot_in_place = in_place;
        let (out, ledger) = export(&mut r, Caps { depth_bounds: false, depth_snapshot_into: into, ..ALL });
        let mut e = Engine::start(out.table());
        (0..4).for_each(|_| e.frame());
        let copy = e.bounds_copy;
        assert_eq!(ledger.lock().expect("ledger").release_count(HandleKind::Texture, copy), 0);
        e.stop();
        assert_sound(&ledger, &what);
        assert_eq!(ledger.lock().expect("ledger").release_count(HandleKind::Texture, copy), 1, "{what}");
        let copies = r.count("depth_snapshot");
        assert_eq!(copies, if into { 1 } else { 4 }, "{what}");
        // The refilled copy keeps its handle on the way through Rust.
        let again: Vec<_> = r.calls.iter().filter(|c| c.name == "depth_snapshot_into").collect();
        assert!(again.iter().all(|c| c.bytes[4..] == copy.to_le_bytes()), "{what}");
    }
}

#[test]
fn a_refused_refill_falls_back_to_a_new_copy() {
    let mut r = Recorder::new();
    r.fail.insert("depth_snapshot_into");
    let (out, ledger) = export(&mut r, Caps { depth_bounds: false, ..ALL });
    let mut e = Engine::start(out.table());
    (0..3).for_each(|_| e.frame());
    e.stop();
    assert_eq!((r.count("depth_snapshot"), r.count("draw")), (3, 3 * DRAWS));
    assert_sound(&ledger, "refused");
}

#[test]
fn the_ledger_sees_what_it_is_for() {
    let run = |f: &dyn Fn(&RsxDrawBackend)| {
        let mut r = Recorder::new();
        let (out, ledger) = export(&mut r, ALL);
        f(&out.table());
        let l = ledger.lock().expect("ledger");
        (l.errors().to_vec(), l.leaks())
    };
    let texture = |t: &RsxDrawBackend| c!(t, texture_create(3, 1, 1, 1, 1, 0, 0));
    let target = |t: &RsxDrawBackend| c!(t, color_target_create(3, 1, 1, null(), 0));

    let twice = run(&|t| {
        let h = texture(t);
        c!(t, texture_release(h));
        c!(t, texture_release(h));
    });
    assert_eq!(twice, (vec![HandleError::NotAlive(HandleKind::Texture, 1)], vec![]));
    let leak = run(&|t| {
        texture(t);
    });
    assert_eq!(leak, (vec![], vec![(HandleKind::Texture, 1)]));
    let used = run(&|t| {
        let h = target(t);
        c!(t, color_target_release(h));
        c!(t, present(h));
    });
    assert_eq!(used, (vec![HandleError::UsedAfterRelease(HandleKind::ColorTarget, 1)], vec![]));
    let view = run(&|t| {
        let h = target(t);
        let v = c!(t, surface_view(h, 0, 0));
        c!(t, texture_release(v));
        c!(t, color_target_release(h));
    });
    assert_eq!(view, (vec![HandleError::ViewReleased(2)], vec![]));
}
