//! Key codes and `controls.json`, with a file the real app has written.

mod support {
    pub mod fixture;
}

use core::ffi::c_int;
use shattered_platform::c_api::*;
use shattered_platform::controls::*;
use std::collections::BTreeSet;
use std::ffi::CString;
use std::path::PathBuf;
use support::fixture::V1_DEFAULTS;

/// `default_config` of `port/input_map.mm`: name, then type and macOS code of
/// both slots. Kept apart from the table in `src/controls.rs`, which holds
/// usages.
const MAC_DEFAULTS: [(&str, [(char, u16); 2]); ACTION_COUNT] = [
    ("move_forward", [('k', 13), ('-', 0)]),
    ("move_back", [('k', 1), ('-', 0)]),
    ("move_left", [('k', 0), ('-', 0)]),
    ("move_right", [('k', 2), ('-', 0)]),
    ("cam_up", [('k', 126), ('-', 0)]),
    ("cam_down", [('k', 125), ('-', 0)]),
    ("cam_left", [('k', 123), ('-', 0)]),
    ("cam_right", [('k', 124), ('-', 0)]),
    ("r3", [('m', 2), ('k', 9)]),
    ("cross", [('k', 49), ('-', 0)]),
    ("square", [('m', 0), ('k', 38)]),
    ("triangle", [('m', 1), ('k', 40)]),
    ("circle", [('k', 14), ('k', 37)]),
    ("r2", [('k', 56), ('-', 0)]),
    ("l2", [('k', 12), ('m', 3)]),
    ("r1", [('k', 3), ('m', 4)]),
    ("l1", [('k', 15), ('-', 0)]),
    ("dpad_down", [('k', 7), ('k', 19)]),
    ("l3", [('k', 8), ('-', 0)]),
    ("start", [('k', 53), ('k', 36)]),
    ("select", [('k', 48), ('-', 0)]),
    ("dpad_up", [('k', 18), ('-', 0)]),
    ("dpad_left", [('k', 20), ('-', 0)]),
    ("dpad_right", [('k', 21), ('-', 0)]),
];

/// A few pairs from the USB HID usage tables, written down by hand.
const KNOWN: [(u16, u16); 14] = [
    (0, 0x04),    // A
    (13, 0x1A),   // W
    (18, 0x1E),   // 1
    (29, 0x27),   // 0
    (36, 0x28),   // Return
    (49, 0x2C),   // Space
    (53, 0x29),   // Escape
    (56, 0xE1),   // Left Shift
    (60, 0xE5),   // Right Shift
    (82, 0x62),   // Num 0
    (111, 0x45),  // F12
    (117, 0x4C),  // Delete
    (123, 0x50),  // Left
    (126, 0x52),  // Up
];

fn one_key(vk: i64) -> String {
    format!(r#"{{"version": 1, "bindings": {{"cross": [{{"type": "key", "code": {vk}}}]}}}}"#)
}

#[test]
fn every_key_goes_to_usb_and_back() {
    assert_eq!(KEYS.len(), 119);
    assert!(KEYS.windows(2).all(|w| w[0].0 < w[1].0), "sorted, each macOS code once");
    let usages: BTreeSet<_> = KEYS.iter().map(|k| k.1).collect();
    assert_eq!(usages.len(), KEYS.len(), "each usage once");
    for &(vk, usage, name) in KEYS {
        assert_eq!(mac_to_usb(vk), Some(usage), "{name}");
        assert_eq!(usb_to_mac(usage), Some(vk), "{name}");
        assert_eq!(usb_name(usage), Some(name));
        assert_eq!((shattered_key_mac_to_usb(vk), shattered_key_usb_to_mac(usage)), (usage, vk), "{name}");
        // And through a file.
        let c = Controls::from_json(&one_key(vk.into())).expect(name);
        assert_eq!(c.bindings[9], [Binding::Key(usage), Binding::None], "{name}");
        let again = Controls::from_json(&c.to_json()).expect(name);
        assert_eq!(again, c, "{name}");
        let Binding::Key(u) = again.bindings[9][0] else { panic!("{name}") };
        assert_eq!(usb_to_mac(u), Some(vk), "{name}");
    }
    for (vk, usage) in KNOWN {
        assert_eq!(mac_to_usb(vk), Some(usage), "{vk}");
    }
}

#[test]
fn keys_without_a_partner() {
    for vk in [52, 63, 66, 127, 128, 0xFFFF] {
        assert_eq!((mac_to_usb(vk), shattered_key_mac_to_usb(vk)), (None, 0), "{vk}");
    }
    for usage in [0, 1, 2, 3, 0x32, 0xE8, 0xFFFF] {
        assert_eq!((usb_to_mac(usage), shattered_key_usb_to_mac(usage)), (None, 0xFFFF), "{usage}");
    }
}

#[test]
fn the_apps_own_file_gives_the_same_bindings() {
    let c = Controls::from_json(V1_DEFAULTS).expect("the app wrote it");
    for (i, (name, slots)) in MAC_DEFAULTS.iter().enumerate() {
        assert_eq!(ACTIONS[i], *name);
        let want = slots.map(|(kind, code)| match kind {
            'k' => Binding::Key(mac_to_usb(code).expect(name)),
            'm' => Binding::MouseButton(code as u8),
            _ => Binding::None,
        });
        assert_eq!(c.bindings[i], want, "{name}");
    }
    assert_eq!(c, Controls::default(), "a new file on Linux has the bindings of the Mac");
}

#[test]
fn migration_changes_the_codes_and_nothing_else() {
    let m = migrate(V1_DEFAULTS).expect("valid");
    assert!(m.changed && m.kept_as_mac_keys.is_empty());
    let (old, new): (Vec<_>, Vec<_>) = (V1_DEFAULTS.lines().collect(), m.text.lines().collect());
    assert_eq!(old.len(), new.len());
    let mut changed = 0;
    for (i, (a, b)) in old.iter().zip(&new).enumerate() {
        if a != b {
            changed += 1;
            let ok = a.contains("\"code\"") && old[i + 1].contains("\"key\"") || a.contains("\"version\"");
            assert!(ok, "line {i}: {a} -> {b}");
        }
    }
    let keys = MAC_DEFAULTS.iter().flat_map(|a| a.1).filter(|s| s.0 == 'k').count();
    // No key of the defaults has the same number in both systems.
    assert_eq!(changed, keys + 1);
}

#[test]
fn a_second_pass_changes_nothing() {
    let once = migrate(V1_DEFAULTS).expect("valid");
    let twice = migrate(&once.text).expect("valid");
    assert!(!twice.changed);
    assert_eq!(twice.text, once.text);
    // 4 is H on the Mac and A in USB: converting it twice would show.
    let h = migrate(&one_key(4)).expect("valid").text;
    assert!(h.contains("\"code\": 11"), "{h}");
    assert_eq!(migrate(&h).expect("valid").text, h);
}

#[test]
fn unknown_fields_comments_and_layout_stay() {
    let v1 = "\u{FEFF}// mine\r\n{\"future\":{\"code\":13,\"type\":\"key\"},  /* \"version\": 9 */\n\t\"version\" : 1,\"mouse_sensitivity\":1.50,\n\
              \"bindings\":{\"cross\":[{\"type\":\"key\",\"note\":\"J\\u00fcrgen\",\"code\":49},{\"code\":0,\"type\":\"mouse\"}],\n\
              \"new_action\":[{\"type\":\"key\",\"code\":0}],\"odd\":7}, \"list\":[1,2.0e1,null]}\n";
    let m = migrate(v1).expect("valid");
    let want = v1
        .replacen("\"version\" : 1", "\"version\" : 2", 1)
        .replacen("\"code\":49", "\"code\":44", 1)
        .replacen("[{\"type\":\"key\",\"code\":0}]", "[{\"type\":\"key\",\"code\":4}]", 1);
    assert_eq!(m.text, want);
    let c = Controls::from_json(v1).expect("valid");
    assert_eq!(c.mouse_sensitivity, 1.5);
    assert_eq!(c.bindings[9], [Binding::Key(0x2C), Binding::MouseButton(0)]);
}

#[test]
fn a_file_without_a_version_is_version_1() {
    let m = migrate(r#"{"bindings": {"cross": [{"type": "key", "code": 0}]}}"#).expect("valid");
    assert_eq!(m.text, "{\n  \"version\" : 2,\"bindings\": {\"cross\": [{\"type\": \"key\", \"code\": 4}]}}");
    assert!(!migrate(&m.text).expect("valid").changed);
    assert!(!migrate(&migrate("{}").expect("valid").text).expect("valid").changed);
}

#[test]
fn a_key_that_only_macos_has_is_kept_and_not_mistaken() {
    let m = migrate(&one_key(63)).expect("valid"); // Fn; usage 63 is F6
    assert_eq!(m.kept_as_mac_keys, [63]);
    let c = Controls::from_json(&m.text).expect("valid");
    assert_eq!(c.bindings[9][0], Binding::MacKey(63));
    assert_eq!(Controls::from_json(&c.to_json()).expect("valid"), c);
}

#[test]
fn wrong_values_keep_the_defaults() {
    // The same rules as `InputMapper::load`.
    let cross = Controls::default().bindings[9];
    for bad in ["\"x\"", "7", "{\"type\":\"key\"}", "{\"type\":\"pad\",\"code\":1}", "{\"type\":\"mouse\",\"code\":5}",
                "{\"type\":\"wheel\",\"code\":2}", "{\"type\":\"key\",\"code\":-1}", "{\"type\":\"key\",\"code\":3}"] {
        let text = format!(r#"{{"version": 2, "bindings": {{"cross": [{bad}]}}}}"#);
        assert_eq!(Controls::from_json(&text).expect(bad).bindings[9], cross, "{bad}");
    }
    let c = Controls::from_json(r#"{"version":2,"mouse_sensitivity":99,"invert_y":1,"bindings":{"cross":[],"l3":[null,{"type":"wheel","code":1}]}}"#)
        .expect("valid");
    assert_eq!((c.mouse_sensitivity, c.invert_y), (3.0, true));
    assert_eq!(c.bindings[9], [Binding::None; 2]);
    assert_eq!(c.bindings[18], [Binding::None, Binding::MouseWheel(1)]);
}

#[test]
fn files_that_are_refused() {
    let refused = |t: &str| migrate(t).expect_err(t);
    for t in ["", "{", "{\"version\":1,}", "{\"a\":01}", "{\"a\":\"\\x\"}", "{} x", "{\"a\":\"\\ud800\"}", "/* {}"] {
        assert!(matches!(refused(t), ControlsError::Json(_)), "{t}");
    }
    assert!(matches!(refused("[]"), ControlsError::NotAnObject));
    assert!(matches!(refused("{\"version\":3}"), ControlsError::Newer(3)));
    for t in ["{\"version\":\"1\"}", "{\"version\":0}", "{\"version\":1.5}", "{\"version\":-1}", "{\"version\":null}"] {
        assert!(matches!(refused(t), ControlsError::BadVersion), "{t}");
    }
    // Two versions: which codes it holds cannot be known.
    assert!(matches!(refused("{\"version\":1,\"version\":2}"), ControlsError::Json(_)));
    assert!(matches!(refused(&"[".repeat(5000)), ControlsError::Json(_)), "no stack overflow");
}

/// A folder of this test alone, inside cargo's target folder.
fn folder(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("controls").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("folder");
    dir
}

#[test]
fn a_file_is_converted_in_place_once() {
    let dir = folder("in_place");
    let (file, backup) = (dir.join("controls.json"), dir.join("controls.json.v1"));
    std::fs::write(&file, V1_DEFAULTS).expect("write");
    let m = migrate_file(&file).expect("converts");
    assert!(m.changed);
    let read = |p: &PathBuf| std::fs::read_to_string(p).expect("read");
    assert_eq!((read(&file), read(&backup)), (m.text.clone(), V1_DEFAULTS.to_owned()));
    assert!(!migrate_file(&file).expect("reads").changed);
    assert_eq!((read(&file), read(&backup)), (m.text, V1_DEFAULTS.to_owned()));

    // A newer or broken file is left alone, and the first backup is kept.
    for text in ["{\"version\":7}", "{broken"] {
        std::fs::write(&file, text).expect("write");
        assert!(migrate_file(&file).is_err());
        assert_eq!(read(&file), text);
    }
    std::fs::write(&file, one_key(0)).expect("write");
    assert!(migrate_file(&file).expect("converts").changed);
    assert_eq!(read(&backup), V1_DEFAULTS);
    let names: Vec<_> = std::fs::read_dir(&dir).expect("list").map(|e| e.expect("entry").file_name()).collect();
    assert_eq!(names.len(), 2, "no temporary file stays: {names:?}");
    assert!(matches!(migrate_file(&dir.join("missing.json")), Err(ControlsError::Io(_))));
}

#[test]
fn the_c_functions() {
    let call = |text: &[u8], cap: usize| -> (c_int, usize, Vec<u8>) {
        let (mut out, mut need) = (vec![0xAAu8; cap], usize::MAX);
        // SAFETY: all pointers are valid for the lengths beside them.
        let rc = unsafe { shattered_controls_migrate(text.as_ptr(), text.len(), out.as_mut_ptr(), cap, &raw mut need) };
        (rc, need, out)
    };
    let want = migrate(V1_DEFAULTS).expect("valid").text;
    let (rc, need, _) = call(V1_DEFAULTS.as_bytes(), 0);
    assert_eq!((rc, need), (1, want.len()));
    let (_, _, out) = call(V1_DEFAULTS.as_bytes(), need);
    assert!(out.iter().all(|b| *b == 0xAA), "no room for the NUL: nothing is written");
    let (rc, _, out) = call(V1_DEFAULTS.as_bytes(), need + 1);
    assert_eq!((rc, &out[..need], out[need]), (1, want.as_bytes(), 0));
    assert_eq!(call(want.as_bytes(), need + 1).0, 0);
    assert_eq!(call(b"{", 9).0, -2);
    assert_eq!(call(b"\xFF", 9).0, -2);
    assert_eq!(call(b"{\"version\":3}", 99).0, -3);

    let file = folder("c").join("controls.json");
    std::fs::write(&file, V1_DEFAULTS).expect("write");
    let path = CString::new(file.to_str().expect("text")).expect("no NUL");
    let missing = CString::new(file.with_extension("none").to_str().expect("text")).expect("no NUL");
    // SAFETY: NUL-terminated texts, or NULL.
    unsafe {
        assert_eq!(shattered_controls_migrate_file(path.as_ptr()), 1);
        assert_eq!(shattered_controls_migrate_file(path.as_ptr()), 0);
        assert_eq!(shattered_controls_migrate_file(missing.as_ptr()), -4);
        assert_eq!(shattered_controls_migrate_file(core::ptr::null()), -1);
        let none = core::ptr::null_mut();
        assert_eq!(shattered_controls_migrate(core::ptr::null(), 5, core::ptr::null_mut(), 0, none), -1);
    }
}
