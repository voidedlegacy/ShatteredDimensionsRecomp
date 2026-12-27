//! Folders, settings, menus and the C tables of a system. Environment and
//! folders are made up; only cargo's own target folder is written to.

use core::ffi::{CStr, c_char, c_int, c_void};
use core::ptr::null;
use shattered_platform::c_api::shattered_standard_path;
use shattered_platform::platform::*;
use shattered_platform::platform_ffi::*;
use shattered_platform::render::DisplaySync;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

fn resolve(os: Os, env: &[(&str, &str)], program: &str) -> Option<StandardPaths> {
    let get = |name: &str| env.iter().find(|(n, _)| *n == name).map(|(_, v)| OsString::from(v));
    StandardPaths::resolve(os, &get, Path::new(program))
}

/// Compares by parts: `join` puts the host's own separator in between.
fn same(a: &Path, b: &str) {
    let norm = |s: &str| s.replace('\\', "/");
    assert_eq!(norm(a.to_str().expect("text")), norm(b));
}

#[test]
fn macos_keeps_its_folders() {
    let app = "/Applications/Shattered Dimensions.app/Contents/MacOS/ShatteredDimensions";
    let p = resolve(Os::MacOs, &[("HOME", "/Users/p")], app).expect("home");
    same(&p.controls_file, "/Users/p/Library/Application Support/Shattered Dimensions/controls.json");
    same(&p.settings_file(), "/Users/p/Library/Application Support/Shattered Dimensions/settings.json");
    same(&p.saves(), "/Users/p/Library/Application Support/Shattered Dimensions/vfs");
    same(&p.log_file(), "/Users/p/Library/Logs/Shattered Dimensions.log");
    same(&p.previous_log_file(), "/Users/p/Library/Logs/Shattered Dimensions (previous).log");
    same(&p.cache(), "/Users/p/Library/Caches/Shattered Dimensions");
    same(&p.resources(), "/Applications/Shattered Dimensions.app/Contents/Resources");
    let bare = resolve(Os::MacOs, &[("HOME", "/Users/p")], "/tmp/b/ShatteredPort").expect("home");
    same(&bare.resources(), "/tmp/b");
    assert_eq!(resolve(Os::MacOs, &[], app), None);
}

#[test]
fn linux_follows_xdg() {
    let p = resolve(Os::Linux, &[("HOME", "/home/p")], "/opt/sd/game").expect("home");
    same(&p.config, "/home/p/.config/shattered-dimensions");
    same(&p.data, "/home/p/.local/share/shattered-dimensions");
    same(&p.cache, "/home/p/.cache/shattered-dimensions");
    same(&p.logs, "/home/p/.local/state/shattered-dimensions");
    same(&p.resources, "/opt/sd");
    let set = [("HOME", "/home/p"), ("XDG_CONFIG_HOME", "/c"), ("XDG_DATA_HOME", "relative"), ("XDG_CACHE_HOME", "")];
    let p = resolve(Os::Linux, &set, "/g").expect("home");
    same(&p.config, "/c/shattered-dimensions");
    same(&p.data, "/home/p/.local/share/shattered-dimensions");
    same(&p.cache, "/home/p/.cache/shattered-dimensions");
    let four = [("XDG_CONFIG_HOME", "/c"), ("XDG_DATA_HOME", "/d"), ("XDG_CACHE_HOME", "/e"), ("XDG_STATE_HOME", "/s")];
    assert!(resolve(Os::Linux, &four, "/g").is_some(), "HOME is not needed then");
    assert_eq!(resolve(Os::Linux, &four[..3], "/g"), None);
}

#[test]
fn windows_uses_app_data() {
    let set = [("APPDATA", "C:\\Users\\p\\AppData\\Roaming"), ("LOCALAPPDATA", "D:\\Local")];
    let p = resolve(Os::Windows, &set, "game.exe").expect("folders");
    same(&p.controls_file, "C:/Users/p/AppData/Roaming/Shattered Dimensions/controls.json");
    same(&p.cache, "D:/Local/Shattered Dimensions/Cache");
    same(&p.logs, "D:/Local/Shattered Dimensions/Logs");
    let p = resolve(Os::Windows, &[("USERPROFILE", "C:\\Users\\p")], "game.exe").expect("folders");
    same(&p.data, "C:/Users/p/AppData/Roaming/Shattered Dimensions");
    same(&p.logs, "C:/Users/p/AppData/Local/Shattered Dimensions/Logs");
    assert!(resolve(Os::Windows, &[("USERPROFILE", "\\\\server\\p")], "g").is_some());
    assert_eq!(resolve(Os::Windows, &[("USERPROFILE", "/home/p")], "g"), None, "not a Windows path");
}

#[test]
fn the_controls_file_can_be_moved() {
    let p = resolve(Os::Linux, &[("HOME", "/h"), ("PORT_CONTROLS_FILE", "my.json")], "/g").expect("home");
    assert_eq!(p.controls_file, Path::new("my.json"));
    let p = resolve(Os::Linux, &[("HOME", "/h"), ("PORT_CONTROLS_FILE", "")], "/g").expect("home");
    same(&p.controls_file, "/h/.config/shattered-dimensions/controls.json");
}

#[test]
fn finding_the_game() {
    // A made-up folder, not the game's data.
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("platform_game");
    let _ = std::fs::remove_dir_all(&root);
    let good = root.join("disc").join("PS3_GAME");
    let other = root.join("other");
    std::fs::create_dir_all(good.join("USRDIR").join("Data")).expect("folder");
    std::fs::create_dir_all(&other).expect("folder");
    std::fs::write(good.join("PARAM.SFO"), b"\0PSF....BLUS30499\0").expect("write");
    std::fs::write(other.join("PARAM.SFO"), b"\0PSF....BLES00000\0").expect("write");
    assert_eq!(find_game(&root.join("disc")), Some(good.clone()));
    assert_eq!(find_game(&good), Some(good.clone()));
    assert_eq!(find_game(&other), None);

    let mut p = resolve(Os::Linux, &[("HOME", "/h")], "/g").expect("home");
    assert_eq!(p.game_dir(), None);
    p.game_dir_setting = Some(good.clone());
    p.game_dir_argument = Some(other);
    assert_eq!(p.game_dir(), Some(good.clone()), "a wrong argument does not hide the setting");
    std::fs::remove_file(good.join("PARAM.SFO")).expect("remove");
    assert_eq!(p.game_dir(), None);
    assert_eq!(p.pick_game_dir(), None);
}

#[test]
fn settings_round_trip_and_keep_the_rest() {
    let s = Settings {
        frame_rate: FrameRate::Uncapped,
        smooth_motion: true,
        game_dir: Some(PathBuf::from("D:\\Spiele\\\"Größe\"")),
    };
    let new = s.write_into("{}").expect("writes");
    assert_eq!(Settings::from_json(&new).expect("reads"), s);
    assert_eq!(s.write_into(&new).expect("writes"), new);
    let old = "{ // note\n \"volume\": 0.50, \"frame_rate\": 60 }";
    let changed = s.write_into(old).expect("writes");
    assert!(changed.contains("// note\n \"volume\": 0.50, \"frame_rate\": 0 }"), "{changed}");
    assert_eq!(Settings::from_json(&changed).expect("reads"), s);
    assert_eq!(Settings::default().write_into(&changed).and_then(|t| Settings::from_json(&t)), Ok(Settings::default()));
    let odd = r#"{"frame_rate": 45, "smooth_motion": "yes", "game_dir": 5}"#;
    assert_eq!(Settings::from_json(odd), Ok(Settings::default()));
    assert!(Settings::from_json("{").is_err() && s.write_into("[]").is_err());
}

#[test]
fn the_picture_menu() {
    let mut s = Settings::default();
    let chosen = |s: &Settings| {
        let items = s.picture_menu(true);
        items.iter().filter(|i| i.kind == MenuKind::Choice(true)).map(|i| i.label.clone()).collect::<Vec<_>>()
    };
    assert_eq!(chosen(&s), ["30 (Original)"]);
    for item in s.clone().picture_menu(true).iter().filter(|i| matches!(i.kind, MenuKind::Choice(_))) {
        assert!(s.pick(item.id));
        assert_eq!(chosen(&s), [item.label.as_str()], "one choice at a time");
    }
    assert_eq!(s.frame_rate, FrameRate::Uncapped);
    assert!(s.pick(Settings::SMOOTH_ITEM));
    let smooth = |s: &Settings| s.picture_menu(true).into_iter().find(|i| i.id == Settings::SMOOTH_ITEM).expect("item");
    assert_eq!((smooth(&s).kind, smooth(&s).enabled), (MenuKind::Check(false), false), "30 only");
    s.frame_rate = FrameRate::Fps30;
    assert_eq!((smooth(&s).kind, smooth(&s).enabled), (MenuKind::Check(true), true));
    assert!(s.picture_menu(false).iter().all(|i| i.id != Settings::SMOOTH_ITEM), "no frame generation, no item");
    for id in [0, 999, 1045, 3000] {
        assert!(!s.pick(id));
    }
    let sync = FrameRate::ALL.map(FrameRate::display_sync);
    assert_eq!(sync, [DisplaySync::Vsync, DisplaySync::Vsync, DisplaySync::Immediate, DisplaySync::Immediate]);
}

// ---- a system written in C -------------------------------------------------

#[derive(Default)]
struct Fake {
    log: Vec<String>,
    events: Vec<CEvent>,
    path: String,
}

fn fake<'a>(user: *mut c_void) -> &'a mut Fake {
    // SAFETY: `user` is the `Fake` of the test, on one thread, one call at a time.
    unsafe { &mut *user.cast::<Fake>() }
}

unsafe extern "C" fn native_handle(_: *mut c_void, out: *mut CNativeWindow) {
    // SAFETY: valid by the header.
    unsafe { *out = CNativeWindow { kind: 3, a: 0x10 as *mut c_void, b: core::ptr::null_mut(), id: 77 } }
}
unsafe extern "C" fn drawable_size(_: *mut c_void, w: *mut u32, h: *mut u32) {
    // SAFETY: valid by the header.
    unsafe { (*w, *h) = (1920, 1080) }
}
unsafe extern "C" fn refresh_hz(user: *mut c_void) -> f32 {
    if fake(user).path.is_empty() { 0.0 } else { 120.0 }
}
unsafe extern "C" fn on(user: *mut c_void, on: c_int) {
    fake(user).log.push(format!("on {on}"));
}
unsafe extern "C" fn pump(user: *mut c_void, event: EventSink, ctx: *mut c_void) -> c_int {
    for e in std::mem::take(&mut fake(user).events) {
        // SAFETY: as the header asks.
        unsafe { event(ctx, &raw const e) }
    }
    c_int::from(!fake(user).path.is_empty())
}
unsafe extern "C" fn key_down(_: *mut c_void, usage: u16) -> c_int {
    c_int::from(usage == 0x2C)
}
unsafe extern "C" fn button_down(_: *mut c_void, button: u8) -> c_int {
    c_int::from(button == 4)
}
unsafe extern "C" fn mouse(_: *mut c_void, x: *mut f32, y: *mut f32) {
    // SAFETY: valid by the header.
    unsafe { (*x, *y) = (1.5, -2.5) }
}
unsafe extern "C" fn key_name(_: *mut c_void, usage: u16, buf: *mut c_char, cap: usize) -> usize {
    // SAFETY: as the header asks.
    unsafe { text(if usage == 0x1C { "Z" } else { "" }, buf, cap) }
}
unsafe extern "C" fn submit(user: *mut c_void, block: *const f32) {
    // SAFETY: 256 frames of 8 channels.
    let block = unsafe { core::slice::from_raw_parts(block, AUDIO_FRAMES * AUDIO_CHANNELS) };
    fake(user).log.push(format!("{} {}", block[0], block[2047]));
}
unsafe extern "C" fn queued(_: *mut c_void) -> u32 {
    512
}
unsafe extern "C" fn path(user: *mut c_void, buf: *mut c_char, cap: usize) -> usize {
    let me = fake(user);
    me.log.push(format!("path {cap}"));
    // SAFETY: as the header asks.
    unsafe { text(&me.path, buf, cap) }
}
unsafe extern "C" fn set_items(user: *mut c_void, items: *const CMenuItem, n: usize) {
    // SAFETY: as the header asks.
    for i in unsafe { core::slice::from_raw_parts(items, n) } {
        // SAFETY: as the header asks.
        let (menu, label) = unsafe { (CStr::from_ptr(i.menu), CStr::from_ptr(i.label)) };
        let line = format!("{} {} {menu:?} {label:?} {} {} {}", i.id, i.kind, i.checked, i.enabled, i.shortcut);
        fake(user).log.push(line);
    }
}
unsafe extern "C" fn open_controls(user: *mut c_void) {
    fake(user).log.push("controls".into());
}
unsafe fn text(s: &str, buf: *mut c_char, cap: usize) -> usize {
    if s.len() < cap {
        // SAFETY: it fits.
        unsafe {
            buf.cast::<u8>().copy_from(s.as_ptr(), s.len());
            buf.add(s.len()).write(0);
        }
    }
    s.len()
}

fn window(f: &mut Fake) -> CWindowTable {
    CWindowTable {
        user: core::ptr::from_mut(f).cast(),
        native_handle: Some(native_handle),
        drawable_size: Some(drawable_size),
        refresh_hz: Some(refresh_hz),
        set_fullscreen: Some(on),
        pump: Some(pump),
        ..CWindowTable::EMPTY
    }
}
fn input(f: &mut Fake) -> CInputTable {
    CInputTable {
        user: core::ptr::from_mut(f).cast(),
        key_down: Some(key_down),
        button_down: Some(button_down),
        take_mouse_delta: Some(mouse),
        set_pointer_captured: Some(on),
        key_name: Some(key_name),
        ..CInputTable::EMPTY
    }
}
fn audio(f: &mut Fake) -> CAudioTable {
    CAudioTable { user: core::ptr::from_mut(f).cast(), submit: Some(submit), queued_frames: Some(queued), ..CAudioTable::EMPTY }
}
fn paths(f: &mut Fake) -> CPathsTable {
    CPathsTable {
        user: core::ptr::from_mut(f).cast(),
        game_dir: Some(path),
        pick_game_dir: Some(path),
        resources: Some(path),
        saves: Some(path),
        cache: Some(path),
        logs: Some(path),
        ..CPathsTable::EMPTY
    }
}
fn overlay(f: &mut Fake) -> COverlayTable {
    COverlayTable {
        user: core::ptr::from_mut(f).cast(),
        set_items: Some(set_items),
        open_controls: Some(open_controls),
        play_cue: Some(on),
        ..COverlayTable::EMPTY
    }
}

#[test]
fn a_window_in_c() {
    let mut f = Fake { path: "x".into(), ..Fake::default() };
    let e = |kind, code, on| CEvent { kind, code, height: 9, on, repeat: 1, ticks: -1.0 };
    f.events = vec![e(1, 8, 0), e(2, 0, 1), e(3, 0x2C, 1), e(4, 3, 0), e(5, 0, 0), e(0, 0, 0), e(6, 0, 0), e(3, 70000, 1)];
    let t = window(&mut f);
    // SAFETY: the table and `f` outlive the window.
    let mut w = unsafe { CWindow::new(&raw const t) }.expect("whole");
    assert_eq!(w.native_handle(), NativeWindow::X11 { display: 0x10 as *mut c_void, window: 77 });
    assert_eq!((w.drawable_size(), w.refresh_hz()), ((1920, 1080), Some(120.0)));
    let mut seen = Vec::new();
    assert!(w.pump(&mut |e| seen.push(e)));
    let want = [
        Event::Resized { width: 8, height: 9 },
        Event::Focus(true),
        Event::Key { usage: 0x2C, down: true, repeat: true },
        Event::MouseButton { button: 3, down: false },
        Event::Wheel { ticks: -1.0 },
        Event::Quit,
    ];
    assert_eq!(seen, want, "unknown events are left out");
    w.set_fullscreen(true);
    fake(t.user).path.clear();
    assert!(!w.pump(&mut |_| ()));
    assert_eq!(w.refresh_hz(), None);
    assert_eq!(fake(t.user).log, ["on 1"]);
}

#[test]
fn a_panic_in_an_event_waits_for_c_to_return() {
    let mut f = Fake { events: vec![CEvent::default(); 2], ..Fake::default() };
    let t = window(&mut f);
    // SAFETY: the table and `f` outlive the window.
    let mut w = unsafe { CWindow::new(&raw const t) }.expect("whole");
    let mut calls = 0;
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        w.pump(&mut |_| {
            calls += 1;
            panic!("planted");
        })
    }));
    assert!(r.is_err());
    assert_eq!(calls, 1);
}

#[test]
fn input_sound_and_menus_in_c() {
    let mut f = Fake::default();
    let (i, a, o) = (input(&mut f), audio(&mut f), overlay(&mut f));
    // SAFETY: the tables and `f` outlive all three.
    let (i, mut a, mut o) =
        unsafe { (CInput::new(&raw const i), CAudioOut::new(&raw const a), COverlay::new(&raw const o)) };
    let i = i.expect("whole");
    assert!(i.key_down(0x2C) && !i.key_down(0x2D) && i.button_down(4) && !i.button_down(0));
    assert_eq!(i.take_mouse_delta(), (1.5, -2.5));
    assert_eq!((i.key_name(0x1C), i.key_name(0x1D), i.key_name(900)), ("Z".into(), "Z".into(), "Key 900".into()));
    i.set_pointer_captured(false);
    let a = a.as_mut().expect("whole");
    let mut block = [0.0; AUDIO_FRAMES * AUDIO_CHANNELS];
    (block[0], block[2047]) = (0.5, 0.25);
    a.submit(&block);
    assert_eq!(a.queued_frames(), 512);
    let o = o.as_mut().expect("whole");
    o.set_items(&Settings::default().picture_menu(true)[4..]);
    o.open_controls();
    o.play_cue(true);
    let want = [
        "on 0",
        "0.5 0.25",
        "1000 4 \"Picture\" \"Uncapped\" 0 1 0",
        "0 1 \"Picture\" \"\" 0 0 0",
        "2000 3 \"Picture\" \"Smooth Motion (Generated Frames, at 30 only)\" 0 1 10",
        "controls",
        "on 1",
    ];
    assert_eq!(f.log, want);
}

#[test]
fn folders_in_c() {
    let mut f = Fake { path: format!("/{}", "ä".repeat(400)), ..Fake::default() };
    let t = paths(&mut f);
    // SAFETY: the table and `f` outlive the value.
    let p = unsafe { CPaths::new(&raw const t) }.expect("whole");
    let long = PathBuf::from(&fake(t.user).path);
    assert_eq!((p.saves(), p.game_dir()), (long.clone(), Some(long.clone())));
    fake(t.user).log.clear();
    assert_eq!(p.pick_game_dir(), Some(long));
    assert_eq!(fake(t.user).log.len(), 1, "the player is asked once");
    fake(t.user).path.clear();
    assert_eq!((p.game_dir(), p.pick_game_dir(), p.logs()), (None, None, PathBuf::new()));
}

#[test]
fn incomplete_tables_are_refused() {
    let mut f = Fake::default();
    let (w, i, a, p, o) = (window(&mut f), input(&mut f), audio(&mut f), paths(&mut f), overlay(&mut f));
    let full = CPlatform { window: &raw const w, input: &raw const i, audio: &raw const a, paths: &raw const p, overlay: &raw const o };
    let check = |c: &CPlatform| {
        // SAFETY: all tables are valid or NULL.
        let text = unsafe { shattered_platform_check(core::ptr::from_ref(c)) };
        // SAFETY: a static text or NULL.
        if text.is_null() { None } else { Some(unsafe { CStr::from_ptr(text) }.to_str().expect("text")) }
    };
    assert_eq!(check(&full), None);
    assert_eq!(check(&CPlatform { audio: null(), ..full }), Some("audio: no table"));
    let small = CPathsTable { size: size_of::<CPathsTable>() as u32 - 1, ..p };
    assert_eq!(check(&CPlatform { paths: &raw const small, ..full }), Some("paths: built with an older header"));
    let hole = COverlayTable { play_cue: None, ..o };
    assert_eq!(check(&CPlatform { overlay: &raw const hole, ..full }), Some("overlay: a callback is NULL"));
    // SAFETY: NULL is allowed.
    assert!(!unsafe { shattered_platform_check(null()) }.is_null());
    // SAFETY: valid tables.
    unsafe {
        assert_eq!(COverlay::new(&raw const hole).err(), Some(TableError::Missing("play_cue")));
        assert_eq!(CPaths::new(&raw const small).err(), Some(TableError::TooSmall));
        assert_eq!(CWindow::new(null()).err(), Some(TableError::Null));
    }
}

#[test]
fn standard_paths_for_c() {
    let p = StandardPaths::of_this_process().expect("cargo has a home folder");
    let want = p.settings_file();
    let want = want.to_str().expect("text");
    let mut buf = vec![0x55u8; 4096];
    // SAFETY: valid for the lengths given.
    unsafe {
        assert_eq!(shattered_standard_path(7, buf.as_mut_ptr().cast(), want.len()), want.len());
        assert_eq!(buf[0], 0x55, "no room for the NUL");
        assert_eq!(shattered_standard_path(7, buf.as_mut_ptr().cast(), buf.len()), want.len());
        assert_eq!((&buf[..want.len()], buf[want.len()]), (want.as_bytes(), 0));
        assert_eq!(shattered_standard_path(10, core::ptr::null_mut(), 0), 0);
        for which in 0..10 {
            assert!(shattered_standard_path(which, core::ptr::null_mut(), 0) > 0, "{which}");
        }
    }
}
