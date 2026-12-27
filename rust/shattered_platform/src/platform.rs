//! What the game needs from a system besides graphics. Everything a player can
//! see or set is decided here once; a system's own file only answers the calls.
//!
//! The Apple files and the SDL2 file implement the traits through the C tables in
//! [`crate::platform_ffi`].

use crate::json::{self, Edits, JsonError, Node, Value};
use crate::render::DisplaySync;
use core::ffi::c_void;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The window, for a graphics backend that draws into it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[allow(missing_docs)]
pub enum NativeWindow {
    /// No window: a headless run.
    #[default]
    None,
    /// An `NSView*` with a Metal layer.
    AppKit { view: *mut c_void },
    /// `HWND` and `HINSTANCE`.
    Win32 { hwnd: *mut c_void, hinstance: *mut c_void },
    /// `Display*` and window ID.
    X11 { display: *mut c_void, window: u64 },
    /// `wl_display*` and `wl_surface*`.
    Wayland { display: *mut c_void, surface: *mut c_void },
    /// `SDL_Window*`.
    Sdl2 { window: *mut c_void },
}

/// Something that happened to the window or in it.
#[derive(Clone, Copy, PartialEq, Debug)]
#[allow(missing_docs)]
pub enum Event {
    /// The user asked to quit.
    Quit,
    /// The drawable has a new size in pixels. 0 by 0 while minimised.
    Resized { width: u32, height: u32 },
    Focus(bool),
    /// USB HID usage.
    Key { usage: u16, down: bool, repeat: bool },
    /// 0 left, 1 right, 2 middle, 3 back, 4 forward.
    MouseButton { button: u8, down: bool },
    /// Up is positive.
    Wheel { ticks: f32 },
}

/// Runs on the main thread. The guest runs on its own thread on every system.
pub trait Window {
    /// The window for the graphics backend.
    fn native_handle(&self) -> NativeWindow;
    /// In pixels.
    fn drawable_size(&self) -> (u32, u32);
    /// Of the display the window is on.
    fn refresh_hz(&self) -> Option<f32>;
    /// Switches full screen.
    fn set_fullscreen(&mut self, on: bool);
    /// Returns false when the user asked to quit. Escape is a key of the game,
    /// not a way to quit.
    fn pump(&mut self, events: &mut dyn FnMut(Event)) -> bool;
}

/// Polled by the pad path. Key codes are USB HID usages on every system.
pub trait Input: Send + Sync {
    /// Whether a key is down.
    fn key_down(&self, usage: u16) -> bool;
    /// Whether a mouse button is down.
    fn button_down(&self, button: u8) -> bool;
    /// Motion since the last call. Hand it on once per frame.
    fn take_mouse_delta(&self) -> (f32, f32);
    /// Hides and holds the pointer, or lets it go.
    fn set_pointer_captured(&self, on: bool);
    /// The name on the user's own keyboard layout, for key art and settings.
    fn key_name(&self, usage: u16) -> String;
}

/// Frames of one audio block.
pub const AUDIO_FRAMES: usize = 256;
/// Channels of one audio frame.
pub const AUDIO_CHANNELS: usize = 8;

/// One 256-frame block of 8 x f32 at 48 kHz. Never fails toward the game.
pub trait AudioOut: Send {
    /// Takes one block, frame by frame.
    fn submit(&mut self, block: &[f32; AUDIO_FRAMES * AUDIO_CHANNELS]);
    /// Frames not played yet. Must go down in real time even without a sound
    /// device, or the game's mixer thread never ends.
    fn queued_frames(&self) -> u32;
}

/// Folders. None of these calls creates one.
pub trait Paths {
    /// The game folder, if one is known and holds the game.
    fn game_dir(&self) -> Option<PathBuf>;
    /// Asks the player.
    fn pick_game_dir(&self) -> Option<PathBuf>;
    /// Files that ship with the program.
    fn resources(&self) -> PathBuf;
    /// The game's own files: saves and the folders of its virtual disc.
    fn saves(&self) -> PathBuf;
    /// Files that can be deleted at any time.
    fn cache(&self) -> PathBuf;
    /// Logs.
    fn logs(&self) -> PathBuf;
}

/// The kind of a [`MenuItem`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(missing_docs)]
pub enum MenuKind {
    Heading,
    Separator,
    Action,
    /// On or off.
    Check(bool),
    /// One of several; true for the chosen one.
    Choice(bool),
}

/// One line of a menu or of the overlay.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct MenuItem {
    /// Names the item when the player picks it. 0 for headings and separators.
    pub id: u32,
    /// The menu it belongs to.
    pub menu: &'static str,
    /// Its text.
    pub label: String,
    /// Its kind and value.
    pub kind: MenuKind,
    /// Off: greyed out.
    pub enabled: bool,
    /// USB HID usage pressed with Command or Control. 0 for none.
    pub shortcut: u16,
}

/// Menus and sounds outside the game's picture.
pub trait Overlay {
    /// Replaces the whole list. Called when a value changes.
    fn set_items(&mut self, items: &[MenuItem]);
    /// Opens the controls window.
    fn open_controls(&mut self);
    /// The sound of a cheat going on or off.
    fn play_cue(&mut self, on: bool);
}

/// The frame rates of the Picture menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[allow(missing_docs)]
pub enum FrameRate {
    #[default]
    Fps30,
    Fps60,
    Fps120,
    Uncapped,
}

impl FrameRate {
    /// In menu order.
    pub const ALL: [Self; 4] = [Self::Fps30, Self::Fps60, Self::Fps120, Self::Uncapped];

    /// The number the port and its settings use. 0 is uncapped.
    pub const fn fps(self) -> u32 {
        match self {
            Self::Fps30 => 30,
            Self::Fps60 => 60,
            Self::Fps120 => 120,
            Self::Uncapped => 0,
        }
    }
    /// The rate for that number.
    pub fn from_fps(fps: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.fps() == fps)
    }
    /// 30 and 60 wait for the display.
    pub const fn display_sync(self) -> DisplaySync {
        match self {
            Self::Fps30 | Self::Fps60 => DisplaySync::Vsync,
            Self::Fps120 | Self::Uncapped => DisplaySync::Immediate,
        }
    }
    const fn label(self) -> &'static str {
        match self {
            Self::Fps30 => "30 (Original)",
            Self::Fps60 => "60",
            Self::Fps120 => "120",
            Self::Uncapped => "Uncapped",
        }
    }
}

/// `settings.json`: what the player chose, apart from the controls.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Settings {
    /// The frame rate.
    pub frame_rate: FrameRate,
    /// Generated in-between frames, at 30 only.
    pub smooth_motion: bool,
    /// The PS3_GAME folder. A setting and not a link, which Windows only lets
    /// administrators make.
    pub game_dir: Option<PathBuf>,
}

impl Settings {
    /// Reads a file. A value that is missing or not understood keeps its default.
    pub fn from_json(text: &str) -> Result<Self, JsonError> {
        let root = json::parse(text)?;
        let rate = root.get("frame_rate")?.and_then(Node::number);
        Ok(Self {
            frame_rate: FrameRate::ALL.into_iter().find(|r| rate == Some(f64::from(r.fps()))).unwrap_or_default(),
            smooth_motion: matches!(root.get("smooth_motion")?, Some(Node { value: Value::Bool(true), .. })),
            game_dir: root.get("game_dir")?.and_then(Node::text).filter(|s| !s.is_empty()).map(PathBuf::from),
        })
    }

    /// Writes the values into an existing file and keeps everything else in it.
    /// Pass "{}" for a new one. A folder whose name is not Unicode is refused.
    pub fn write_into(&self, text: &str) -> Result<String, JsonError> {
        let root = json::parse(text)?;
        if root.entries().is_none() {
            return Err(JsonError { what: "not an object", at: root.span.start });
        }
        let dir = match &self.game_dir {
            None => "null".to_owned(),
            Some(p) => json::quote(p.to_str().ok_or(JsonError { what: "the folder's name is not Unicode", at: 0 })?),
        };
        // One value at a time: `set` places a new entry behind the brace, and
        // two of those would need a comma between them.
        let mut text = text.to_owned();
        let values = [
            ("game_dir", dir),
            ("smooth_motion", self.smooth_motion.to_string()),
            ("frame_rate", self.frame_rate.fps().to_string()),
        ];
        for (name, value) in values {
            let mut edits = Edits::default();
            edits.set(&json::parse(&text)?, name, &value)?;
            text = edits.apply(&text);
        }
        Ok(text)
    }

    /// The Picture menu. Item IDs: [`Self::RATE_ITEM`] plus the frame rate, and
    /// [`Self::SMOOTH_ITEM`]. Without frame generation the item is not shown.
    pub fn picture_menu(&self, has_frame_gen: bool) -> Vec<MenuItem> {
        const MENU: &str = "Picture";
        let item = |id, label: &str, kind, enabled, shortcut| MenuItem {
            id,
            menu: MENU,
            label: label.to_owned(),
            kind,
            enabled,
            shortcut,
        };
        let mut items = vec![item(0, "Frame Rate", MenuKind::Heading, false, 0)];
        items.extend(FrameRate::ALL.map(|r| {
            item(Self::RATE_ITEM + r.fps(), r.label(), MenuKind::Choice(r == self.frame_rate), true, 0)
        }));
        if has_frame_gen {
            // At a higher rate every frame shown is the game's own.
            let can = self.frame_rate == FrameRate::Fps30;
            items.push(item(0, "", MenuKind::Separator, false, 0));
            items.push(item(
                Self::SMOOTH_ITEM,
                "Smooth Motion (Generated Frames, at 30 only)",
                MenuKind::Check(self.smooth_motion && can),
                can,
                0x0A, // G
            ));
        }
        items
    }

    /// The ID of the "Uncapped" item; the other rates add their number.
    pub const RATE_ITEM: u32 = 1000;
    /// The ID of the Smooth Motion item.
    pub const SMOOTH_ITEM: u32 = 2000;

    /// Applies a picked item. False: not an item of this menu.
    pub fn pick(&mut self, id: u32) -> bool {
        if id == Self::SMOOTH_ITEM {
            self.smooth_motion = !self.smooth_motion;
            return true;
        }
        match id.checked_sub(Self::RATE_ITEM).and_then(FrameRate::from_fps) {
            Some(rate) => {
                self.frame_rate = rate;
                true
            }
            None => false,
        }
    }
}

/// The systems whose folder rules are known.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(missing_docs)]
pub enum Os {
    MacOs,
    /// Linux and other systems with XDG folders.
    Linux,
    Windows,
}

impl Os {
    /// The one this was built for.
    pub const HOST: Self = if cfg!(target_os = "macos") {
        Self::MacOs
    } else if cfg!(windows) {
        Self::Windows
    } else {
        Self::Linux
    };

    /// By this system's rules, not the host's, so all three can be tested on one.
    fn is_absolute(self, path: &Path) -> bool {
        let text = path.as_os_str().as_encoded_bytes();
        match self {
            Self::Windows => {
                matches!(text, [d, b':', b'\\' | b'/', ..] if d.is_ascii_alphabetic()) || text.starts_with(b"\\\\")
            }
            _ => text.starts_with(b"/"),
        }
    }
}

const NAME: &str = "Shattered Dimensions";
const XDG_NAME: &str = "shattered-dimensions";

/// The usual folders of a system. Nothing is read or created when they are
/// worked out.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct StandardPaths {
    /// Settings and controls.
    pub config: PathBuf,
    /// Data that must be kept.
    pub data: PathBuf,
    /// Data that can be deleted.
    pub cache: PathBuf,
    /// Logs.
    pub logs: PathBuf,
    /// Files that ship with the program.
    pub resources: PathBuf,
    /// `controls.json`, or what `PORT_CONTROLS_FILE` names.
    pub controls_file: PathBuf,
    /// From the command line on a first start.
    pub game_dir_argument: Option<PathBuf>,
    /// From [`Settings::game_dir`].
    pub game_dir_setting: Option<PathBuf>,
}

impl StandardPaths {
    /// Works out the folders from the environment. `program` is the executable.
    /// `None`: the environment names no home folder.
    pub fn resolve(os: Os, env: &dyn Fn(&str) -> Option<OsString>, program: &Path) -> Option<Self> {
        // The XDG rules want a relative path ignored; it is no use elsewhere
        // either.
        let folder = |name: &str| env(name).map(PathBuf::from).filter(|p| os.is_absolute(p));
        let program_dir = program.parent().unwrap_or(Path::new(""));
        let (config, data, cache, logs, resources) = match os {
            Os::MacOs => {
                // Where the app has always kept them.
                let library = folder("HOME")?.join("Library");
                let support = library.join("Application Support").join(NAME);
                let in_bundle = program_dir.ends_with("Contents/MacOS");
                let resources = match program_dir.parent() {
                    Some(contents) if in_bundle => contents.join("Resources"),
                    _ => program_dir.to_owned(),
                };
                (support.clone(), support, library.join("Caches").join(NAME), library.join("Logs"), resources)
            }
            Os::Linux => {
                let home = folder("HOME");
                let xdg = |name: &str, usual: &str| {
                    Some(folder(name).or_else(|| Some(home.as_ref()?.join(usual)))?.join(XDG_NAME))
                };
                (
                    xdg("XDG_CONFIG_HOME", ".config")?,
                    xdg("XDG_DATA_HOME", ".local/share")?,
                    xdg("XDG_CACHE_HOME", ".cache")?,
                    xdg("XDG_STATE_HOME", ".local/state")?,
                    program_dir.to_owned(),
                )
            }
            Os::Windows => {
                let profile = folder("USERPROFILE");
                let known = |name: &str, usual: &str| {
                    Some(folder(name).or_else(|| Some(profile.as_ref()?.join("AppData").join(usual)))?.join(NAME))
                };
                let roaming = known("APPDATA", "Roaming")?;
                let local = known("LOCALAPPDATA", "Local")?;
                (roaming.clone(), roaming, local.join("Cache"), local.join("Logs"), program_dir.to_owned())
            }
        };
        let controls_file = env("PORT_CONTROLS_FILE")
            .filter(|v| !v.is_empty())
            .map_or_else(|| config.join("controls.json"), PathBuf::from);
        Some(Self {
            config,
            data,
            cache,
            logs,
            resources,
            controls_file,
            game_dir_argument: None,
            game_dir_setting: None,
        })
    }

    /// The folders of this system for this process.
    pub fn of_this_process() -> Option<Self> {
        Self::resolve(Os::HOST, &|name| std::env::var_os(name), &std::env::current_exe().ok()?)
    }

    /// `settings.json`.
    pub fn settings_file(&self) -> PathBuf {
        self.config.join("settings.json")
    }
    /// The log of this session.
    pub fn log_file(&self) -> PathBuf {
        self.logs.join("Shattered Dimensions.log")
    }
    /// The log of the session before, which holds the evidence after a freeze.
    pub fn previous_log_file(&self) -> PathBuf {
        self.logs.join("Shattered Dimensions (previous).log")
    }
}

impl Paths for StandardPaths {
    /// The argument first, then the setting. A folder that no longer holds the
    /// game does not count.
    fn game_dir(&self) -> Option<PathBuf> {
        [&self.game_dir_argument, &self.game_dir_setting].into_iter().flatten().find_map(|p| find_game(p))
    }
    /// There is no dialog here. A platform file wraps this type and adds one.
    fn pick_game_dir(&self) -> Option<PathBuf> {
        None
    }
    fn resources(&self) -> PathBuf {
        self.resources.clone()
    }
    fn saves(&self) -> PathBuf {
        self.data.join("vfs")
    }
    fn cache(&self) -> PathBuf {
        self.cache.clone()
    }
    fn logs(&self) -> PathBuf {
        self.logs.clone()
    }
}

/// The disc's title ID.
pub const TITLE_ID: &str = "BLUS30499";

/// The PS3_GAME folder in or at `folder`, if it is this game's.
pub fn find_game(folder: &Path) -> Option<PathBuf> {
    // PARAM.SFO is a few KB. More than that is not one.
    const LIMIT: u64 = 1 << 20;
    [folder.to_owned(), folder.join("PS3_GAME")].into_iter().find(|dir| {
        let sfo = dir.join("PARAM.SFO");
        std::fs::metadata(&sfo).is_ok_and(|m| m.is_file() && m.len() <= LIMIT)
            && std::fs::read(&sfo).is_ok_and(|b| b.windows(TITLE_ID.len()).any(|w| w == TITLE_ID.as_bytes()))
            && dir.join("USRDIR").join("Data").exists()
    })
}
