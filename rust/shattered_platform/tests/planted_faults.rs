//! Do the other tests notice a mistake? This one plants mistakes in a copy of
//! the crate, one at a time, and expects the named test file to fail each time.
//!
//! It compiles the crate once for every fault, so it runs only on request:
//! `cargo test --test planted_faults -- --ignored`

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Mutex;

struct Fault {
    file: &'static str,
    good: &'static str,
    bad: &'static str,
    test: &'static str,
}

const fn fault(file: &'static str, good: &'static str, bad: &'static str, test: &'static str) -> Fault {
    Fault { file, good, bad, test }
}

const FFI: &str = "render_ffi.rs";
const PASS: &str = "render_passthrough";
const CAPS: &str = "render_caps";
const RPC2: &str = "pipeline_cache";

const FAULTS: &[Fault] = &[
    // The adapter.
    fault(FFI, "s.dynamic.scissor = Rect { x, y, w, h }", "s.dynamic.scissor = Rect { x: y, y: x, w, h }", PASS),
    fault(FFI, "s.dynamic.stencil_ref = stencil_ref", "s.dynamic.stencil_ref = stencil_ref & 0x7F", PASS),
    fault(FFI, "(s.vs.take(), s.ps.take())", "(s.ps.take(), s.vs.take())", PASS),
    fault(FFI, "(s.vs.take(), s.ps.take())", "(s.vs, s.ps)", PASS),
    fault(FFI, "                depth: s.depth,", "                depth: None,", PASS),
    fault(FFI, "                mask |= 1 << unit;", "                if texture.is_some() { mask |= 1 << unit; }", PASS),
    fault(FFI, "if indices.is_null() { None }", "if indices.is_null() { Some(&[][..]) }", PASS),
    fault(FFI, "let d = &p.dynamic;", "let d = &DynamicState { viewport: p.dynamic.viewport.map(f32::floor), ..p.dynamic };", PASS),
    fault(FFI, "                b.release_texture(t);", "                b.release_texture(t); b.release_texture(t);", CAPS),
    fault(FFI, "c_call!(self.depth_snapshot_into(src.get(), dst.get()) or 0)", "c_call!(self.depth_snapshot(src.get(), dst.get(), 1) or 0)", CAPS),
    fault(FFI, "match catch_unwind(AssertUnwindSafe(|| f(state))) {", "match Ok::<R, ()>(f(state)) {", PASS),
    fault(FFI, "        c_call!(self.shutdown() or ());", "", PASS),
    fault(FFI, "Some(n) => product(pitch, n)?.checked_add(last?),", "Some(n) => product(pitch, n + 1),", PASS),
    fault("render.rs", "Self::Bc1 | Self::Bc2 | Self::Bc3 => h.div_ceil(4)", "Self::Bc1 | Self::Bc2 | Self::Bc3 => h / 4", PASS),
    // The flags.
    fault(FFI, "color_snapshot: when!(color_snapshot, x_color_snapshot)", "color_snapshot: Some(x_color_snapshot)", CAPS),
    fault(FFI, "when!(depth_as_color, x_depth_as_color)", "when!(depth_pair_as_color, x_depth_as_color)", CAPS),
    fault(FFI, "color_write: self.color_target_write.is_some()", "color_write: true", CAPS),
    fault(FFI, "depth_bias: self.set_depth_bias.is_some()", "depth_bias: self.set_blend_color.is_some()", CAPS),
    fault(FFI, "texture_upload_ordered: c_int::from(caps.ordered_uploads)", "texture_upload_ordered: 1", CAPS),
    fault(FFI, "        table.drop_missing(&inner);", "", CAPS),
    fault(FFI, "..Caps::ALL });", "..caps });", CAPS),
    fault(FFI, "if backend.caps() != s.caps {", "if false {", CAPS),
    // Key codes and migration.
    fault("controls.rs", "(12, 0x14, \"Q\"),\n    (13, 0x1A, \"W\"),", "(12, 0x1A, \"Q\"),\n    (13, 0x14, \"W\"),", "controls"),
    fault("controls.rs", "if version(&root)? == VERSION {", "if version(&root)? > VERSION {", "controls"),
    fault("controls.rs", "    edits.set(&root, \"version\", &VERSION.to_string())?;", "", "controls"),
    fault("controls.rs", "(Some(\"key\"), Some(vk))", "(Some(\"key\" | \"mouse\"), Some(vk))", "controls"),
    fault("controls.rs", "            edits.replace(kind.span.clone(), \"\\\"mac_key\\\"\");", "", "controls"),
    fault("controls.rs", ".write(true).create_new(true)", ".write(true).create(true).truncate(true)", "controls"),
    fault("controls.rs", "[Key(0xE1), Free],        // Left Shift", "[Key(0xE5), Free],", "controls"),
    fault("json.rs", "match found.next() {", "match None::<&(String, Node)> {", "controls"),
    // The pipeline list.
    fault("pipeline_cache.rs", "if crc != crc32(&data[..8 + len]) {", "if crc == 1 {", RPC2),
    fault("pipeline_cache.rs", "if crc != crc32(&data[..12]) {", "if crc == 1 {", RPC2),
    fault("pipeline_cache.rs", "if version != VERSION || flags != 0 {", "if flags != 0 {", RPC2),
    fault("pipeline_cache.rs", "if r.take() != Some(MAGIC) {", "if r.take::<4>().is_none() {", RPC2),
    fault("pipeline_cache.rs", "            Some(e) => Err(e),", "            Some(_) => Ok(list),", RPC2),
    fault("pipeline_cache.rs", "if !self.known.insert(record.identity()) {", "if false {", RPC2),
    fault("pipeline_cache.rs", "        same.state.alpha_ref_raw = 0;", "", RPC2),
    fault("pipeline_cache.rs", "        same.encode()", "        same.topology = Topology::Lines;\n        same.encode()", RPC2),
    fault("pipeline_cache.rs", "if !self.programs.contains_key(&key) {", "if key.1 == 0 {", RPC2),
    fault("pipeline_cache.rs", "        list.taken = used;", "        list.taken = 0;", RPC2),
    fault("pipeline_cache.rs", "1_469_598_103_934_665_603", "14_695_981_039_346_656_037", RPC2),
    // The tables of a system.
    fault("platform_ffi.rs", "read() < size_of::<Self>() as u32", "read() < 8", "platform"),
    fault("platform_ffi.rs", "4 => Event::MouseButton { button: u8::try_from(self.code).ok()?, down: on }", "4 => Event::MouseButton { button: u8::try_from(self.code).ok()?, down: !on }", "platform"),
    fault("platform.rs", ".filter(|p| os.is_absolute(p))", "", "platform"),
];

const WORKSPACE: &str = r#"
[workspace]
[workspace.package]
version = "0.1.0"
edition = "2024"
rust-version = "1.85"
publish = false
"#;

/// `fs::copy` keeps the old time on some systems, and cargo would then go on with
/// the build of the last fault.
fn fresh(from: &Path, to: &Path) {
    std::fs::write(to, std::fs::read(from).expect("read")).expect("write");
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("folder");
    for e in std::fs::read_dir(from).expect("list") {
        let e = e.expect("entry");
        let to = to.join(e.file_name());
        if e.file_type().expect("type").is_dir() {
            copy(&e.path(), &to);
        } else if e.file_name() != "planted_faults.rs" {
            fresh(&e.path(), &to);
        }
    }
}

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .args(["test", "--offline", "--quiet"])
        .args(args)
        .current_dir(dir)
        .env("CARGO_TARGET_DIR", dir.join("target"))
        .env_remove("PS3RECOMP_DIR")
        .output()
        .expect("cargo runs")
}

#[test]
#[ignore = "compiles the crate once for each fault"]
fn every_planted_fault_is_found() {
    const WORKERS: usize = 3;
    let source = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("planted_faults");
    let missed = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for worker in 0..WORKERS {
            let (root, missed) = (&root, &missed);
            s.spawn(move || {
                let dir = root.join(worker.to_string());
                for part in ["src", "tests", "include"] {
                    let _ = std::fs::remove_dir_all(dir.join(part));
                    copy(&source.join(part), &dir.join(part));
                }
                // Outside the repository's workspace the copy is one of its own.
                let manifest = std::fs::read_to_string(source.join("Cargo.toml")).expect("read");
                std::fs::write(dir.join("Cargo.toml"), manifest + WORKSPACE).expect("write");
                let clean = run(&dir, &["--tests"]);
                assert!(clean.status.success(), "the copy fails without a fault: {clean:?}");
                for (i, f) in FAULTS.iter().enumerate().filter(|(i, _)| i % WORKERS == worker) {
                    let file = dir.join("src").join(f.file);
                    let good = std::fs::read_to_string(&file).expect("read");
                    assert_eq!(good.matches(f.good).count(), 1, "fault {i} needs one place: {}", f.good);
                    std::fs::write(&file, good.replacen(f.good, f.bad, 1)).expect("write");
                    let out = run(&dir, &["--test", f.test]);
                    std::fs::write(&file, good).expect("write");
                    let text = [&out.stdout[..], &out.stderr[..]].map(String::from_utf8_lossy).concat();
                    assert!(!text.contains("could not compile"), "fault {i} does not compile:\n{text}");
                    let found = !out.status.success() && text.contains("panicked");
                    eprintln!("fault {i:2} {} in {:18} {}", if found { "found " } else { "MISSED" }, f.file, f.bad.trim());
                    if !found {
                        missed.lock().expect("list").push(f.bad);
                    }
                }
            });
        }
    });
    let missed = missed.into_inner().expect("list");
    assert!(missed.is_empty(), "{} of {} faults were missed: {missed:#?}", missed.len(), FAULTS.len());
}
