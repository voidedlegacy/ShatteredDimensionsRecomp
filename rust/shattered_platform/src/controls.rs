//! Key codes and `controls.json`.
//!
//! Version 1, written by the macOS app, holds macOS virtual key codes. Version 2
//! holds USB HID usages (usage page 7), which SDL2 scancodes share. A file is
//! converted once; its version says which codes it holds.

use crate::json::{self, Edits, JsonError, Node, Value};
use core::fmt;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// The version this module writes.
pub const VERSION: u32 = 2;

/// macOS virtual key code (`kVK_*`), USB HID usage, name. Sorted by key code.
///
/// Two keys have no fixed partner. On an ISO keyboard macOS swaps codes 10 and
/// 50; the ANSI reading is used here. Insert on a PC keyboard arrives as
/// `kVK_Help`, and Apple's own Help key reports the Insert usage.
pub const KEYS: &[(u16, u16, &str)] = &[
    (0, 0x04, "A"),
    (1, 0x16, "S"),
    (2, 0x07, "D"),
    (3, 0x09, "F"),
    (4, 0x0B, "H"),
    (5, 0x0A, "G"),
    (6, 0x1D, "Z"),
    (7, 0x1B, "X"),
    (8, 0x06, "C"),
    (9, 0x19, "V"),
    (10, 0x64, "ISO Section"),
    (11, 0x05, "B"),
    (12, 0x14, "Q"),
    (13, 0x1A, "W"),
    (14, 0x08, "E"),
    (15, 0x15, "R"),
    (16, 0x1C, "Y"),
    (17, 0x17, "T"),
    (18, 0x1E, "1"),
    (19, 0x1F, "2"),
    (20, 0x20, "3"),
    (21, 0x21, "4"),
    (22, 0x23, "6"),
    (23, 0x22, "5"),
    (24, 0x2E, "="),
    (25, 0x26, "9"),
    (26, 0x24, "7"),
    (27, 0x2D, "-"),
    (28, 0x25, "8"),
    (29, 0x27, "0"),
    (30, 0x30, "]"),
    (31, 0x12, "O"),
    (32, 0x18, "U"),
    (33, 0x2F, "["),
    (34, 0x0C, "I"),
    (35, 0x13, "P"),
    (36, 0x28, "Return"),
    (37, 0x0F, "L"),
    (38, 0x0D, "J"),
    (39, 0x34, "'"),
    (40, 0x0E, "K"),
    (41, 0x33, ";"),
    (42, 0x31, "\\"),
    (43, 0x36, ","),
    (44, 0x38, "/"),
    (45, 0x11, "N"),
    (46, 0x10, "M"),
    (47, 0x37, "."),
    (48, 0x2B, "Tab"),
    (49, 0x2C, "Space"),
    (50, 0x35, "`"),
    (51, 0x2A, "Backspace"),
    (53, 0x29, "Escape"),
    (54, 0xE7, "Right Command"),
    (55, 0xE3, "Left Command"),
    (56, 0xE1, "Left Shift"),
    (57, 0x39, "Caps Lock"),
    (58, 0xE2, "Left Option"),
    (59, 0xE0, "Left Control"),
    (60, 0xE5, "Right Shift"),
    (61, 0xE6, "Right Option"),
    (62, 0xE4, "Right Control"),
    (64, 0x6C, "F17"),
    (65, 0x63, "Num ."),
    (67, 0x55, "Num *"),
    (69, 0x57, "Num +"),
    (71, 0x53, "Num Clear"),
    (72, 0x80, "Volume Up"),
    (73, 0x81, "Volume Down"),
    (74, 0x7F, "Mute"),
    (75, 0x54, "Num /"),
    (76, 0x58, "Num Enter"),
    (78, 0x56, "Num -"),
    (79, 0x6D, "F18"),
    (80, 0x6E, "F19"),
    (81, 0x67, "Num ="),
    (82, 0x62, "Num 0"),
    (83, 0x59, "Num 1"),
    (84, 0x5A, "Num 2"),
    (85, 0x5B, "Num 3"),
    (86, 0x5C, "Num 4"),
    (87, 0x5D, "Num 5"),
    (88, 0x5E, "Num 6"),
    (89, 0x5F, "Num 7"),
    (90, 0x6F, "F20"),
    (91, 0x60, "Num 8"),
    (92, 0x61, "Num 9"),
    (93, 0x89, "JIS Yen"),
    (94, 0x87, "JIS Underscore"),
    (95, 0x85, "JIS Num ,"),
    (96, 0x3E, "F5"),
    (97, 0x3F, "F6"),
    (98, 0x40, "F7"),
    (99, 0x3C, "F3"),
    (100, 0x41, "F8"),
    (101, 0x42, "F9"),
    (102, 0x91, "JIS Eisu"),
    (103, 0x44, "F11"),
    (104, 0x90, "JIS Kana"),
    (105, 0x68, "F13"),
    (106, 0x6B, "F16"),
    (107, 0x69, "F14"),
    (109, 0x43, "F10"),
    (110, 0x65, "Menu"),
    (111, 0x45, "F12"),
    (113, 0x6A, "F15"),
    (114, 0x49, "Insert"),
    (115, 0x4A, "Home"),
    (116, 0x4B, "Page Up"),
    (117, 0x4C, "Delete"),
    (118, 0x3D, "F4"),
    (119, 0x4D, "End"),
    (120, 0x3B, "F2"),
    (121, 0x4E, "Page Down"),
    (122, 0x3A, "F1"),
    (123, 0x50, "Left"),
    (124, 0x4F, "Right"),
    (125, 0x51, "Down"),
    (126, 0x52, "Up"),
];

/// The USB HID usage of a macOS key code. `None` for a key USB has no usage for,
/// such as Fn (63).
pub fn mac_to_usb(vk: u16) -> Option<u16> {
    KEYS.iter().find(|k| k.0 == vk).map(|k| k.1)
}

/// The macOS key code of a USB HID usage.
pub fn usb_to_mac(usage: u16) -> Option<u16> {
    KEYS.iter().find(|k| k.1 == usage).map(|k| k.0)
}

/// What the key is called on a US keyboard. For names on the player's own
/// keyboard ask [`crate::platform::Input::key_name`].
pub fn usb_name(usage: u16) -> Option<&'static str> {
    KEYS.iter().find(|k| k.1 == usage).map(|k| k.2)
}

/// Usages a binding may hold: the first letter up to the last modifier.
const USAGES: core::ops::RangeInclusive<u16> = 0x04..=0xE7;

/// What a slot is bound to.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Binding {
    /// Nothing.
    #[default]
    None,
    /// A key, as USB HID usage.
    Key(u16),
    /// A key that only macOS has, as macOS key code. Unbound elsewhere.
    MacKey(u16),
    /// 0 left, 1 right, 2 middle, 3 back, 4 forward.
    MouseButton(u8),
    /// 0 up, 1 down.
    MouseWheel(u8),
}

/// How many actions there are.
pub const ACTION_COUNT: usize = 24;
/// Bindings of one action.
pub const SLOTS: usize = 2;

/// The actions by their name in the file, in the order of `Action` in
/// `port/input_map.h`.
pub const ACTIONS: [&str; ACTION_COUNT] = [
    "move_forward",
    "move_back",
    "move_left",
    "move_right",
    "cam_up",
    "cam_down",
    "cam_left",
    "cam_right",
    "r3",
    "cross",
    "square",
    "triangle",
    "circle",
    "r2",
    "l2",
    "r1",
    "l1",
    "dpad_down",
    "l3",
    "start",
    "select",
    "dpad_up",
    "dpad_left",
    "dpad_right",
];

/// The whole of `controls.json`.
#[derive(Clone, PartialEq, Debug)]
pub struct Controls {
    /// 0.1 to 3.
    pub mouse_sensitivity: f64,
    /// Mouse up looks down.
    pub invert_y: bool,
    /// By action, in the order of [`ACTIONS`].
    pub bindings: [[Binding; SLOTS]; ACTION_COUNT],
}

impl Default for Controls {
    /// The defaults of `port/input_map.mm`.
    fn default() -> Self {
        use Binding::{Key, MouseButton as Mouse, None as Free};
        Self {
            mouse_sensitivity: 1.0,
            invert_y: false,
            bindings: [
                [Key(0x1A), Free],        // W
                [Key(0x16), Free],        // S
                [Key(0x04), Free],        // A
                [Key(0x07), Free],        // D
                [Key(0x52), Free],        // Up
                [Key(0x51), Free],        // Down
                [Key(0x50), Free],        // Left
                [Key(0x4F), Free],        // Right
                [Mouse(2), Key(0x19)],    // Middle click, V
                [Key(0x2C), Free],        // Space
                [Mouse(0), Key(0x0D)],    // Left click, J
                [Mouse(1), Key(0x0E)],    // Right click, K
                [Key(0x08), Key(0x0F)],   // E, L
                [Key(0xE1), Free],        // Left Shift
                [Key(0x14), Mouse(3)],    // Q, back
                [Key(0x09), Mouse(4)],    // F, forward
                [Key(0x15), Free],        // R
                [Key(0x1B), Key(0x1F)],   // X, 2
                [Key(0x06), Free],        // C
                [Key(0x29), Key(0x28)],   // Escape, Return
                [Key(0x2B), Free],        // Tab
                [Key(0x1E), Free],        // 1
                [Key(0x20), Free],        // 3
                [Key(0x21), Free],        // 4
            ],
        }
    }
}

/// Why a file was not read or converted. The file is left alone.
#[derive(Debug)]
#[allow(missing_docs)]
pub enum ControlsError {
    Json(JsonError),
    /// The document is not an object.
    NotAnObject,
    /// `version` is not a whole number from 1 up.
    BadVersion,
    /// Made by a newer version of the game.
    Newer(u32),
    Io(io::Error),
}

impl fmt::Display for ControlsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(e) => write!(f, "controls file: {e}"),
            Self::NotAnObject => f.write_str("controls file: not an object"),
            Self::BadVersion => f.write_str("controls file: bad version"),
            Self::Newer(v) => write!(f, "controls file: version {v} is newer than {VERSION}"),
            Self::Io(e) => write!(f, "controls file: {e}"),
        }
    }
}

impl std::error::Error for ControlsError {}

impl From<JsonError> for ControlsError {
    fn from(e: JsonError) -> Self {
        Self::Json(e)
    }
}

impl From<io::Error> for ControlsError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// The version of a file. One without a version is from before there was a
/// second one.
fn version(root: &Node) -> Result<u32, ControlsError> {
    if root.entries().is_none() {
        return Err(ControlsError::NotAnObject);
    }
    match root.get("version")? {
        None => Ok(1),
        Some(Node { value: Value::Number(n), .. }) if *n >= 1.0 && *n <= f64::from(u32::MAX) && n.fract() == 0.0 => {
            match *n as u32 {
                v if v > VERSION => Err(ControlsError::Newer(v)),
                v => Ok(v),
            }
        }
        Some(_) => Err(ControlsError::BadVersion),
    }
}

/// A file in version 2.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Migrated {
    /// The file. Everything but the version and the key codes is as it was.
    pub text: String,
    /// False when the file was in version 2 already; `text` is then the input.
    pub changed: bool,
    /// Key codes that USB has no usage for. They are kept as `mac_key`, which
    /// is unbound on other systems.
    pub kept_as_mac_keys: Vec<i64>,
}

/// Converts version 1 to version 2 and leaves version 2 alone.
pub fn migrate(text: &str) -> Result<Migrated, ControlsError> {
    let root = json::parse(text)?;
    if version(&root)? == VERSION {
        return Ok(Migrated { text: text.to_owned(), changed: false, kept_as_mac_keys: Vec::new() });
    }
    let mut edits = Edits::default();
    let mut kept = Vec::new();
    edits.set(&root, "version", &VERSION.to_string())?;
    let actions = root.get("bindings")?.and_then(Node::entries).unwrap_or_default();
    for slot in actions.iter().filter_map(|(_, slots)| slots.elements()).flatten() {
        let (Some(kind), Some(code)) = (slot.get("type")?, slot.get("code")?) else { continue };
        // The app cuts a fraction off, so 13.5 has always been key 13.
        let (Some("key"), Some(vk)) = (kind.text(), code.number().map(|n| n.trunc() as i64)) else { continue };
        if let Some(usage) = u16::try_from(vk).ok().and_then(mac_to_usb) {
            edits.replace(code.span.clone(), usage.to_string());
        } else {
            // Left as "key", version 2 would read it as another key.
            edits.replace(kind.span.clone(), "\"mac_key\"");
            kept.push(vk);
        }
    }
    Ok(Migrated { text: edits.apply(text), changed: true, kept_as_mac_keys: kept })
}

fn read_binding(node: &Node) -> Result<Option<Binding>, JsonError> {
    if node.value == Value::Null {
        return Ok(Some(Binding::None));
    }
    let Some(kind) = node.get("type")?.and_then(Node::text) else { return Ok(None) };
    if kind == "none" {
        return Ok(Some(Binding::None));
    }
    let Some(code) = node.get("code")?.and_then(Node::number) else { return Ok(None) };
    let code = code.trunc();
    if !(0.0..=65535.0).contains(&code) {
        return Ok(None);
    }
    let code = code as u16;
    Ok(match kind {
        "key" if USAGES.contains(&code) => Some(Binding::Key(code)),
        "mac_key" if code < 128 => Some(Binding::MacKey(code)),
        "mouse" if code <= 4 => Some(Binding::MouseButton(code as u8)),
        "wheel" if code <= 1 => Some(Binding::MouseWheel(code as u8)),
        _ => None,
    })
}

impl Controls {
    /// Reads either version. As in the app, an action that is missing or not
    /// understood keeps its default.
    pub fn from_json(text: &str) -> Result<Self, ControlsError> {
        let text = migrate(text)?.text;
        let root = json::parse(&text)?;
        let mut c = Self::default();
        if let Some(n) = root.get("mouse_sensitivity")?.and_then(Node::number) {
            c.mouse_sensitivity = n.clamp(0.1, 3.0);
        }
        if let Some(n) = root.get("invert_y")?.and_then(Node::number) {
            c.invert_y = n != 0.0;
        }
        let Some(bindings) = root.get("bindings")? else { return Ok(c) };
        for (name, slots) in ACTIONS.iter().zip(&mut c.bindings) {
            let Some(list) = bindings.get(name)?.and_then(Node::elements) else { continue };
            let mut new = [Binding::None; SLOTS];
            let mut good = true;
            for (slot, node) in new.iter_mut().zip(list) {
                match read_binding(node)? {
                    Some(b) => *slot = b,
                    None => good = false,
                }
            }
            if good {
                *slots = new;
            }
        }
        Ok(c)
    }

    /// Version 2 in the layout of the app's own files: sorted names, two spaces.
    pub fn to_json(&self) -> String {
        let mut order: Vec<_> = ACTIONS.iter().zip(&self.bindings).collect();
        order.sort_by_key(|(name, _)| **name);
        let actions: Vec<String> = order
            .into_iter()
            .map(|(name, slots)| {
                let slots = slots.map(|b| {
                    let (kind, code) = match b {
                        Binding::None => return "      null".to_owned(),
                        Binding::Key(c) => ("key", c),
                        Binding::MacKey(c) => ("mac_key", c),
                        Binding::MouseButton(c) => ("mouse", c.into()),
                        Binding::MouseWheel(c) => ("wheel", c.into()),
                    };
                    format!("      {{\n        \"code\" : {code},\n        \"type\" : \"{kind}\"\n      }}")
                });
                format!("    \"{name}\" : [\n{}\n    ]", slots.join(",\n"))
            })
            .collect();
        let sensitivity = (self.mouse_sensitivity.clamp(0.1, 3.0) * 1000.0).round() / 1000.0;
        format!(
            "{{\n  \"bindings\" : {{\n{}\n  }},\n  \"invert_y\" : {},\n  \"mouse_sensitivity\" : {sensitivity},\n  \"version\" : {VERSION}\n}}",
            actions.join(",\n"),
            self.invert_y
        )
    }
}

fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Converts a file in place. The old one stays beside it as `<name>.v1`. Every
/// step leaves a whole file behind, and an older `.v1` is never overwritten.
///
/// Call it only once the program reads usages: the macOS app of today takes any
/// file for version 1.
pub fn migrate_file(path: &Path) -> Result<Migrated, ControlsError> {
    let text = std::fs::read_to_string(path)?;
    let new = migrate(&text)?;
    if !new.changed {
        return Ok(new);
    }
    match std::fs::OpenOptions::new().write(true).create_new(true).open(beside(path, ".v1")) {
        Ok(mut f) => {
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    let tmp = beside(path, ".tmp");
    let written = std::fs::write(&tmp, &new.text).and_then(|()| std::fs::rename(&tmp, path));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(new)
}
