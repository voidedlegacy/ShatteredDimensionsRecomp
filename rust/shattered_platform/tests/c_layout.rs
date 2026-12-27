//! The C headers against the Rust types: sizes, offsets and every signature, as
//! compile-time checks in C.
//!
//! Needs a C compiler: `SHATTERED_CC`, else `cc`. `PS3RECOMP_DIR` names a patched
//! ps3recomp and adds its headers. The generated files stay in cargo's `tmp`
//! folder, to be compiled for other systems with the same flags.

use core::mem::{align_of, offset_of, size_of};
use shattered_platform::platform_ffi::*;
use shattered_platform::render::*;
use shattered_platform::render_ffi::*;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Checks(String);

impl Checks {
    fn is(&mut self, what: &str, value: usize) {
        writeln!(self.0, "_Static_assert({what} == {value}, \"{what}\");").expect("memory");
    }
    fn layout(&mut self, name: &str, size: usize, align: usize, fields: &[(&str, usize)]) {
        self.is(&format!("sizeof({name})"), size);
        self.is(&format!("_Alignof({name})"), align);
        for (field, at) in fields {
            self.is(&format!("offsetof({name}, {field})"), *at);
        }
    }
    fn signatures(&mut self, table: &str, list: &[(&str, Vec<&str>, &str)]) {
        for (name, args, ret) in list {
            let args: String = args.iter().map(|a| format!(", {}", c_type(a))).collect();
            let t = format!("{} (*)(void*{args})", if ret.is_empty() { "void" } else { c_type(ret) });
            writeln!(
                self.0,
                "_Static_assert(_Generic((({table}*)0)->{name}, {t}: 1, default: 0), \"{table}.{name}: {t}\");"
            )
            .expect("memory");
        }
    }
}

fn c_type(rust: &str) -> &'static str {
    match rust.replace(' ', "").as_str() {
        "c_int" => "int",
        "u8" => "uint8_t",
        "u16" => "uint16_t",
        "u32" => "uint32_t",
        "usize" => "size_t",
        "*mut*mutu8" => "uint8_t**",
        "*mut*mutu16" => "uint16_t**",
        "*constu64" => "const uint64_t*",
        "f32" => "float",
        "*constc_void" => "const void*",
        "*mutc_void" => "void*",
        "*constc_char" => "const char*",
        "*mutc_char" => "char*",
        "*constu32" => "const uint32_t*",
        "*mutu32" => "uint32_t*",
        "*constf32" => "const float*",
        "*mutf32" => "float*",
        "*constSampler" => "const rsx_be_sampler_desc*",
        "*constRenderState" => "const rsx_be_render_state*",
        "*constVertexLayout" => "const rsx_vertex_layout_plan*",
        "*mutCNativeWindow" => "shattered_native_window*",
        "*constCMenuItem" => "const shattered_menu_item*",
        "EventSink" => "shattered_event_fn",
        other => panic!("no C type for {other}"),
    }
}

macro_rules! offsets {
    ($t:ty: $($f:ident),*) => { [$((stringify!($f), offset_of!($t, $f))),*] };
}

fn compile(name: &str, text: &str, include: &[&Path]) {
    let file = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::write(&file, text).expect("write");
    let cc = std::env::var("SHATTERED_CC").unwrap_or_else(|_| "cc".into());
    let mut run = Command::new(&cc);
    run.args(["-std=c11", "-Wall", "-Wextra", "-Werror", "-fsyntax-only"]).arg(&file);
    for dir in include {
        run.arg("-I").arg(dir);
    }
    match run.output() {
        Ok(o) => assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr)),
        // Windows machines without a C compiler still get the other tests.
        Err(e) => eprintln!("NOT CHECKED: {cc}: {e}. {} holds the checks", file.display()),
    }
}

#[test]
fn shattered_platform_h() {
    let mut c = Checks("#include \"shattered_platform.h\"\n".into());
    macro_rules! table {
        ($($rust:ident $name:expr;)*) => { $(
            c.layout($name, size_of::<$rust>(), align_of::<$rust>(), &$rust::offsets());
            c.signatures($name, &$rust::signatures());
        )* };
    }
    table! {
        CWindowTable "shattered_window_vtable";
        CInputTable "shattered_input_vtable";
        CAudioTable "shattered_audio_vtable";
        CPathsTable "shattered_paths_vtable";
        COverlayTable "shattered_overlay_vtable";
    }
    macro_rules! data {
        ($($rust:ident $name:expr, $($f:ident)*;)*) => { $(
            c.layout($name, size_of::<$rust>(), align_of::<$rust>(), &offsets!($rust: $($f),*));
        )* };
    }
    data! {
        CNativeWindow "shattered_native_window", kind a b id;
        CEvent "shattered_event", kind code height on repeat ticks;
        CMenuItem "shattered_menu_item", id kind menu label checked enabled shortcut;
        CPlatform "shattered_platform", window input audio paths overlay;
        BackendExtras "shattered_backend_extras", user set_display_sync stats frame_gen_enabled frame_gen_set;
    }
    for (name, value) in [
        ("SHATTERED_WINDOW_SDL2", 5),
        ("SHATTERED_EVENT_WHEEL", 5),
        ("SHATTERED_ITEM_CHOICE", 4),
        ("SHATTERED_PATH_PREVIOUS_LOG_FILE", 9),
        ("SHATTERED_AUDIO_FRAMES", shattered_platform::platform::AUDIO_FRAMES),
        ("SHATTERED_AUDIO_CHANNELS", shattered_platform::platform::AUDIO_CHANNELS),
    ] {
        c.is(name, value);
    }
    compile("layout_platform.c", &c.0, &[&Path::new(env!("CARGO_MANIFEST_DIR")).join("include")]);
}

#[test]
fn rsx_draw_engine_h() {
    let Some(dir) = std::env::var_os("PS3RECOMP_DIR") else {
        eprintln!("NOT CHECKED: PS3RECOMP_DIR is not set");
        return;
    };
    let mut c = Checks("#include \"rsx_draw_engine.h\"\n#include <stddef.h>\n".into());
    let table = "rsx_draw_backend";
    c.layout(table, size_of::<RsxDrawBackend>(), align_of::<RsxDrawBackend>(), &RsxDrawBackend::offsets());
    assert_eq!(RsxDrawBackend::signatures().len(), 46);
    c.signatures(table, &RsxDrawBackend::signatures());
    let fields: Vec<_> = RenderState::FIELDS.iter().enumerate().map(|(i, f)| (*f, i * 4)).collect();
    c.layout("rsx_be_render_state", size_of::<RenderState>(), 4, &fields);
    let fields = offsets!(VertexLayout: mask, stride, count, attrs, slot_by_attr);
    c.layout("rsx_vertex_layout_plan", size_of::<VertexLayout>(), 4, &fields);
    let fields = offsets!(Sampler: min_linear, mag_linear, mip_linear, mip_present, wrap_s, wrap_t, wrap_r, border, min_lod, max_lod);
    c.layout("rsx_be_sampler_desc", size_of::<Sampler>(), 4, &fields);
    let formats = [
        "NONE", "R8", "R8G8", "R8G8B8A8", "BC1", "BC2", "BC3", "R16", "R16G16", "R16G16F", "R16G16B16A16F", "R32F",
        "R32G32B32A32F",
    ];
    for (name, f) in formats.iter().zip(Format::ALL) {
        c.is(&format!("RSX_BE_FMT_{name}"), f as usize);
    }
    for (name, t) in [
        ("UNSUPPORTED", Topology::Unsupported),
        ("POINTS", Topology::Points),
        ("LINES", Topology::Lines),
        ("LINE_STRIP", Topology::LineStrip),
        ("TRIANGLES", Topology::Triangles),
        ("TRIANGLE_STRIP", Topology::TriangleStrip),
    ] {
        c.is(&format!("RSX_TOPOLOGY_{name}"), t as usize);
    }
    for (name, r) in [
        ("VERTEX_RING", FlushReason::VertexRing),
        ("GUEST_REFERENCE", FlushReason::GuestReference),
        ("SHUTDOWN", FlushReason::Shutdown),
    ] {
        c.is(&format!("RSX_BE_FLUSH_{name}"), r.raw() as usize);
    }
    for (name, n) in [
        ("RSX_BE_CLEAR_DEPTH", 1),
        ("RSX_BE_CLEAR_STENCIL", 2),
        ("RSX_BE_MAX_COLOR_TARGETS", MAX_COLOR_TARGETS),
        ("RSX_BE_MAX_TEXTURES", MAX_TEXTURES),
        ("RSX_BE_MAX_VERTEX_TEXTURES", MAX_VERTEX_TEXTURES),
        ("RSX_DSP_NUM_VERTEX_ATTR", MAX_VERTEX_ATTRIBUTES),
    ] {
        c.is(name, n);
    }
    let dir = PathBuf::from(dir);
    compile("layout_engine.c", &c.0, &[&dir.join("libs/video"), &dir.join("include"), &dir.join("libs")]);
}
