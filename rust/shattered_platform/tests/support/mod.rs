//! A graphics backend written against the C interface. It draws nothing and
//! writes down every call with every byte it was given.
#![allow(dead_code)]

use core::ffi::{CStr, c_char, c_int, c_void};
use shattered_platform::render::{RenderState, Sampler, VertexLayout};
use shattered_platform::render_ffi::{BackendExtras, RsxDrawBackend};
use std::collections::BTreeSet;

/// One call: its name and its arguments as bytes, pointed-to data included.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Call {
    pub name: &'static str,
    pub bytes: Vec<u8>,
}

#[derive(Default)]
pub struct Recorder {
    pub calls: Vec<Call>,
    /// Callbacks that answer 0 (or -1) from now on.
    pub fail: BTreeSet<&'static str>,
    /// `depth_snapshot` hands out one texture again and again, as Vulkan does.
    pub snapshot_in_place: bool,
    pub last_snapshot: u32,
    pub init_result: c_int,
    next: u32,
}

impl Recorder {
    pub fn new() -> Box<Self> {
        Box::new(Self::default())
    }
    pub fn count(&self, name: &str) -> usize {
        self.calls.iter().filter(|c| c.name == name).count()
    }
    pub fn names(&self) -> Vec<&'static str> {
        self.calls.iter().map(|c| c.name).collect()
    }
    fn handle(&mut self, name: &'static str) -> u32 {
        if self.fail.contains(name) {
            return 0;
        }
        self.next += 1;
        self.next
    }

    /// The full table: the 41 callbacks that draw, and the render scale.
    pub fn table(&mut self) -> RsxDrawBackend {
        RsxDrawBackend {
            user: core::ptr::from_mut(self).cast(),
            init: Some(init),
            shutdown: Some(shutdown),
            submit_and_wait: Some(submit_and_wait),
            texture_create: Some(texture_create),
            texture_upload: Some(texture_upload),
            texture_release: Some(texture_release),
            color_target_create: Some(color_target_create),
            color_target_release: Some(color_target_release),
            color_target_write: Some(color_target_write),
            surface_view: Some(surface_view),
            depth_target_create: Some(depth_target_create),
            depth_target_release: Some(depth_target_release),
            depth_snapshot: Some(depth_snapshot),
            pipeline_create: Some(pipeline_create),
            pipeline_release: Some(pipeline_release),
            bind_targets: Some(bind_targets),
            bind_pipeline: Some(bind_pipeline),
            bind_vs_constants: Some(bind_vs_constants),
            bind_ps_constants: Some(bind_ps_constants),
            bind_textures: Some(bind_textures),
            bind_vertex_textures: Some(bind_vertex_textures),
            set_viewport: Some(set_viewport),
            set_scissor: Some(set_scissor),
            set_stencil_ref: Some(set_stencil_ref),
            set_depth_bounds: Some(set_depth_bounds),
            set_blend_color: Some(set_blend_color),
            set_depth_bias: Some(set_depth_bias),
            draw: Some(draw),
            clear_color: Some(clear_color),
            clear_depth_stencil: Some(clear_depth_stencil),
            present: Some(present),
            readback: Some(readback),
            depth_readback: Some(depth_readback),
            color_snapshot: Some(color_snapshot),
            texture_create_3d: Some(texture_create_3d),
            texture_upload_3d: Some(texture_upload_3d),
            texture_upload_ordered: 1,
            depth_as_color: Some(depth_as_color),
            depth_pair_as_color: Some(depth_pair_as_color),
            clear_color_rect: Some(clear_color_rect),
            clear_depth_stencil_rect: Some(clear_depth_stencil_rect),
            depth_snapshot_into: Some(depth_snapshot_into),
            render_scale2: Some(render_scale2),
            ..RsxDrawBackend::EMPTY
        }
    }

    pub fn extras(&mut self) -> BackendExtras {
        BackendExtras {
            user: core::ptr::from_mut(self).cast(),
            set_display_sync: Some(set_display_sync),
            stats: Some(stats),
            frame_gen_enabled: Some(frame_gen_enabled),
            frame_gen_set: Some(frame_gen_set),
        }
    }
}

/// Bytes of one argument.
trait Arg {
    fn put(&self, out: &mut Vec<u8>);
}
macro_rules! numbers {
    ($($t:ty),*) => { $(impl Arg for $t { fn put(&self, out: &mut Vec<u8>) { out.extend(self.to_le_bytes()); } })* };
}
numbers!(u8, u32, i32, f32);

/// `len` bytes behind a pointer. A NULL is told apart from an empty one.
struct Mem(*const c_void, usize);
impl Arg for Mem {
    fn put(&self, out: &mut Vec<u8>) {
        out.push(u8::from(!self.0.is_null()));
        if !self.0.is_null() {
            out.extend((self.1 as u64).to_le_bytes());
            // SAFETY: the callers below pass the size that the header gives.
            out.extend(unsafe { core::slice::from_raw_parts(self.0.cast::<u8>(), self.1) });
        }
    }
}

/// Bytes of an image whose last row ends with its last texel.
fn image(pitch: u32, rows: u32, last: u32) -> usize {
    if rows == 0 { 0 } else { pitch as usize * (rows as usize - 1) + last as usize }
}

fn bytes(args: &[&dyn Arg]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for a in args {
        a.put(&mut bytes);
    }
    bytes
}

fn note<'a>(user: *mut c_void, call: Call) -> &'a mut Recorder {
    // SAFETY: `user` is the `Recorder` that made the table; the tests keep it
    // alive and call from one thread.
    let me = unsafe { &mut *user.cast::<Recorder>() };
    me.calls.push(call);
    me
}

/// Declares a callback. `log` lists what is written down; the body gives the
/// result.
macro_rules! callback {
    ($name:ident($($a:ident: $t:ty),*) $(-> $ret:ty)?; log $($log:expr),*; $me:ident => $body:expr) => {
        pub unsafe extern "C" fn $name(user: *mut c_void, $($a: $t),*) $(-> $ret)? {
            #[allow(unused_variables)]
            let $me = note(user, Call { name: stringify!($name), bytes: bytes(&[$(&$log),*]) });
            $body
        }
    };
}

callback!(init(w: u32, h: u32) -> c_int; log w, h; me => me.init_result);
callback!(shutdown(); log; me => ());
callback!(submit_and_wait(reason: u32); log reason; me => ());
callback!(texture_create(f: u32, w: u32, h: u32, mips: u32, faces: u32, remap: u32, rsx: u32) -> u32;
    log f, w, h, mips, faces, remap, rsx; me => me.handle("texture_create"));
callback!(texture_upload(t: u32, face: u32, mip: u32, w: u32, h: u32, src: *const c_void, row: u32, rows: u32);
    log t, face, mip, w, h, Mem(src, (row * rows) as usize), row, rows; me => ());
callback!(texture_release(t: u32); log t; me => ());
callback!(color_target_create(f: u32, w: u32, h: u32, seed: *const c_void, row: u32) -> u32;
    log f, w, h, Mem(seed, image(row, h, w * 4)), row; me => me.handle("color_target_create"));
callback!(color_target_release(t: u32); log t; me => ());
callback!(color_target_write(t: u32, x: u32, y: u32, w: u32, h: u32, rows: *const c_void, row: u32);
    log t, x, y, w, h, Mem(rows, image(row, h, w * 4)), row; me => ());
callback!(surface_view(t: u32, remap: u32, rsx: u32) -> u32; log t, remap, rsx; me => me.handle("surface_view"));
callback!(depth_target_create(w: u32, h: u32) -> u32; log w, h; me => me.handle("depth_target_create"));
callback!(depth_target_release(t: u32); log t; me => ());
callback!(depth_snapshot(t: u32, w: u32, h: u32) -> u32; log t, w, h; me => {
    if !me.snapshot_in_place || me.last_snapshot == 0 {
        me.last_snapshot = me.handle("depth_snapshot");
    }
    me.last_snapshot
});
callback!(pipeline_create(vs: *const c_char, ps: *const c_char, rs: *const RenderState, layout: *const VertexLayout,
        stride: u32, f: u32, count: u32) -> u32;
    log text(vs), text(ps), Mem(rs.cast(), size_of::<RenderState>()), layout_bytes(layout), stride, f, count;
    me => me.handle("pipeline_create"));
callback!(pipeline_release(p: u32); log p; me => ());
callback!(bind_targets(t: *const u32, count: u32, depth: u32); log Mem(t.cast(), count as usize * 4), count, depth; me => ());
callback!(bind_pipeline(p: u32); log p; me => ());
callback!(bind_vs_constants(p: *const c_void, n: u32); log Mem(p, n as usize), n; me => ());
callback!(bind_ps_constants(p: *const c_void, n: u32); log Mem(p, n as usize), n; me => ());
callback!(bind_textures(t: *const u32, s: *const Sampler, mask: u32); log Units(t, s, mask), mask; me => ());
callback!(bind_vertex_textures(t: *const u32, s: *const Sampler, mask: u32); log Units(t, s, mask), mask; me => ());
callback!(set_viewport(x: f32, y: f32, w: f32, h: f32); log x, y, w, h; me => ());
callback!(set_scissor(x: u32, y: u32, w: u32, h: u32); log x, y, w, h; me => ());
callback!(set_stencil_ref(r: u32); log r; me => ());
callback!(set_depth_bounds(lo: f32, hi: f32); log lo, hi; me => ());
callback!(set_blend_color(c: *const f32); log Mem(c.cast(), 16); me => ());
callback!(set_depth_bias(slope: f32, units: f32, bits: u32); log slope, units, bits; me => ());
callback!(draw(topology: u32, v: *const c_void, n: u32, stride: u32, i: *const u32, ni: u32);
    log topology, Mem(v, (n * stride) as usize), n, stride, Mem(i.cast(), ni as usize * 4), ni; me => ());
callback!(clear_color(t: u32, c: *const f32); log t, Mem(c.cast(), 16); me => ());
callback!(clear_depth_stencil(t: u32, flags: u32, z: f32, s: u8); log t, flags, z, s; me => ());
callback!(present(t: u32); log t; me => ());
callback!(readback(t: u32, x: u32, y: u32, w: u32, h: u32, out: *mut c_void, pitch: u32);
    log t, x, y, w, h, pitch; me => {
    // Only the texels are written, never the gap between rows. The tests read
    // four bytes per texel.
    for r in 0..h {
        for b in 0..w * 4 {
            // SAFETY: inside the rows the caller vouches for.
            unsafe { out.cast::<u8>().add((r * pitch + b) as usize).write((r * 31 + b + 1) as u8) }
        }
    }
});
callback!(depth_readback(t: u32, x: u32, y: u32, w: u32, h: u32, out: *mut f32, pitch: u32) -> c_int;
    log t, x, y, w, h; me => {
    if me.fail.contains("depth_readback") { return -1; }
    for r in 0..h {
        for c in 0..w {
            // SAFETY: as above.
            unsafe { out.add((r * pitch / 4 + c) as usize).write((r * 100 + c) as f32 / 1024.0) }
        }
    }
    0
});
callback!(color_snapshot(t: u32) -> u32; log t; me => me.handle("color_snapshot"));
callback!(texture_create_3d(f: u32, w: u32, h: u32, d: u32, mips: u32, remap: u32, rsx: u32) -> u32;
    log f, w, h, d, mips, remap, rsx; me => me.handle("texture_create_3d"));
callback!(texture_upload_3d(t: u32, z: u32, mip: u32, w: u32, h: u32, src: *const c_void, row: u32);
    log t, z, mip, w, h, Mem(src, (row * h.div_ceil(4)) as usize), row; me => ());
callback!(depth_as_color(t: u32, w: u32, h: u32, rsx: u32) -> u32; log t, w, h, rsx; me => me.handle("depth_as_color"));
callback!(depth_pair_as_color(t: u32, below: u32, split: u32, w: u32, h: u32, rsx: u32) -> u32;
    log t, below, split, w, h, rsx; me => me.handle("depth_pair_as_color"));
callback!(clear_color_rect(t: u32, c: *const f32, x: u32, y: u32, w: u32, h: u32);
    log t, Mem(c.cast(), 16), x, y, w, h; me => ());
callback!(clear_depth_stencil_rect(t: u32, flags: u32, z: f32, s: u8, x: u32, y: u32, w: u32, h: u32);
    log t, flags, z, s, x, y, w, h; me => ());
callback!(depth_snapshot_into(t: u32, dst: u32) -> u32; log t, dst; me => {
    if me.fail.contains("depth_snapshot_into") { 0 } else { dst }
});
/// 1.5x. Not written down: the engine may ask at any time.
unsafe extern "C" fn render_scale2(_user: *mut c_void) -> u32 {
    3
}
callback!(set_display_sync(vsync: c_int); log vsync; me => ());
callback!(frame_gen_enabled() -> c_int; log; me => 1);
callback!(frame_gen_set(on: c_int); log on; me => ());

unsafe extern "C" fn stats(user: *mut c_void, out: *mut u64) {
    note(user, Call { name: "stats", bytes: Vec::new() });
    // SAFETY: three entries, as in the header.
    unsafe { out.cast::<[u64; 3]>().write([11, 22, 33]) }
}

fn text(p: *const c_char) -> Mem {
    // SAFETY: NUL-terminated by the header.
    Mem(p.cast(), unsafe { CStr::from_ptr(p) }.to_bytes_with_nul().len())
}

/// The fields without the three bytes of padding at the end.
fn layout_bytes(p: *const VertexLayout) -> Mem {
    Mem(p.cast(), core::mem::offset_of!(VertexLayout, slot_by_attr) + 16)
}

/// Handles and samplers of the units in the mask. The others are not defined.
struct Units(*const u32, *const Sampler, u32);
impl Arg for Units {
    fn put(&self, out: &mut Vec<u8>) {
        for unit in (0..32).filter(|u| self.2 >> u & 1 != 0) {
            // SAFETY: both arrays have an entry for each unit in the mask.
            unsafe {
                self.0.add(unit).read().put(out);
                Mem(self.1.add(unit).cast(), size_of::<Sampler>()).put(out);
            }
        }
    }
}

/// Calls a callback of a table that must have it.
#[macro_export]
macro_rules! c {
    ($t:expr, $f:ident($($arg:expr),*)) => {
        // SAFETY: the tests pass pointers that are valid for the call.
        unsafe { ($t.$f.expect(stringify!($f)))($t.user, $($arg),*) }
    };
}
