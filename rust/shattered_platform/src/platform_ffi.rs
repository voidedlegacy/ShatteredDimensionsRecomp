//! The platform traits on top of C function tables, so that a system's own file
//! needs no Rust and nothing else needs that system's language. The tables are
//! declared in `include/shattered_platform.h`.
//!
//! Every table starts with its size. A file built against an older header is
//! refused instead of being read past its end.

use crate::platform::*;
use core::ffi::{CStr, c_char, c_int, c_void};
use core::mem::{offset_of, size_of};
use std::ffi::CString;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::PathBuf;

/// `shattered_native_window`.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
#[allow(missing_docs)]
pub struct CNativeWindow {
    /// 0 none, 1 AppKit, 2 Win32, 3 X11, 4 Wayland, 5 SDL2.
    pub kind: u32,
    /// View, HWND, Display, wl_display or SDL_Window.
    pub a: *mut c_void,
    /// HINSTANCE or wl_surface.
    pub b: *mut c_void,
    /// X11 window ID.
    pub id: u64,
}

/// `shattered_event`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
#[allow(missing_docs)]
pub struct CEvent {
    /// 0 quit, 1 resized, 2 focus, 3 key, 4 mouse button, 5 wheel.
    pub kind: u32,
    /// Width, usage or button.
    pub code: u32,
    /// Height.
    pub height: u32,
    /// Focus, key or button: 1 for on.
    pub on: u8,
    /// Key: 1 for a repeat.
    pub repeat: u8,
    /// Wheel ticks, up is positive.
    pub ticks: f32,
}

/// `shattered_menu_item`.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
#[allow(missing_docs)]
pub struct CMenuItem {
    pub id: u32,
    /// 0 heading, 1 separator, 2 action, 3 check, 4 choice.
    pub kind: u32,
    /// UTF-8, valid during the call.
    pub menu: *const c_char,
    /// UTF-8, valid during the call.
    pub label: *const c_char,
    pub checked: u8,
    pub enabled: u8,
    pub shortcut: u16,
}

/// Receives the events of one `pump`.
pub type EventSink = unsafe extern "C" fn(*mut c_void, *const CEvent);

macro_rules! vtable {
    ($(#[$doc:meta])* $name:ident { $($f:ident($($arg:ty),*) $(-> $ret:ty)?;)* }) => {
        $(#[$doc])*
        #[derive(Clone, Copy)]
        #[repr(C)]
        #[allow(missing_docs)]
        pub struct $name {
            /// `sizeof` of the table as its author saw it.
            pub size: u32,
            pub user: *mut c_void,
            $(pub $f: Option<unsafe extern "C" fn(*mut c_void $(, $arg)*) $(-> $ret)?>,)*
        }

        impl $name {
            /// An empty table of the right size.
            pub const EMPTY: Self = Self { size: size_of::<Self>() as u32, user: core::ptr::null_mut(), $($f: None,)* };

            /// Copies a table if it is whole.
            ///
            /// # Safety
            /// `table` must be NULL or point to at least `size` readable bytes,
            /// where `size` is its first field.
            pub unsafe fn load(table: *const Self) -> Result<Self, TableError> {
                if table.is_null() || !table.is_aligned() {
                    return Err(TableError::Null);
                }
                // SAFETY: `size` comes first and the caller vouches for it. The
                // rest is read only if it is there.
                let table = unsafe {
                    if (&raw const (*table).size).read() < size_of::<Self>() as u32 {
                        return Err(TableError::TooSmall);
                    }
                    table.read()
                };
                $(if table.$f.is_none() { return Err(TableError::Missing(stringify!($f))); })*
                Ok(table)
            }
            /// Name, argument types and result of every callback, as Rust
            /// spells them, for checks against the C header.
            pub fn signatures() -> Vec<(&'static str, Vec<&'static str>, &'static str)> {
                vec![$((stringify!($f), vec![$(stringify!($arg)),*], concat!($(stringify!($ret))?)),)*]
            }
            /// Byte offset of every callback, for layout checks.
            pub fn offsets() -> Vec<(&'static str, usize)> {
                vec![("size", offset_of!(Self, size)), ("user", offset_of!(Self, user)), $((stringify!($f), offset_of!(Self, $f)),)*]
            }
        }
    };
}

/// Why a table was refused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TableError {
    /// There is no table.
    Null,
    /// Made with an older header.
    TooSmall,
    /// This callback is NULL.
    Missing(&'static str),
}

vtable! {
    /// `shattered_window_vtable`.
    CWindowTable {
        native_handle(*mut CNativeWindow);
        drawable_size(*mut u32, *mut u32);
        refresh_hz() -> f32;
        set_fullscreen(c_int);
        pump(EventSink, *mut c_void) -> c_int;
    }
}
vtable! {
    /// `shattered_input_vtable`.
    CInputTable {
        key_down(u16) -> c_int;
        button_down(u8) -> c_int;
        take_mouse_delta(*mut f32, *mut f32);
        set_pointer_captured(c_int);
        key_name(u16, *mut c_char, usize) -> usize;
    }
}
vtable! {
    /// `shattered_audio_vtable`.
    CAudioTable {
        submit(*const f32);
        queued_frames() -> u32;
    }
}
vtable! {
    /// `shattered_paths_vtable`.
    CPathsTable {
        game_dir(*mut c_char, usize) -> usize;
        pick_game_dir(*mut c_char, usize) -> usize;
        resources(*mut c_char, usize) -> usize;
        saves(*mut c_char, usize) -> usize;
        cache(*mut c_char, usize) -> usize;
        logs(*mut c_char, usize) -> usize;
    }
}
vtable! {
    /// `shattered_overlay_vtable`.
    COverlayTable {
        set_items(*const CMenuItem, usize);
        open_controls();
        play_cue(c_int);
    }
}

/// Calls a callback that `load` found to be there.
macro_rules! call {
    ($self:ident.$f:ident($($arg:expr),*) or $default:expr) => {
        match $self.0.$f {
            // SAFETY: `new` vouches for the table; pointers in the arguments are
            // valid during the call.
            Some(f) => unsafe { f($self.0.user, $($arg),*) },
            None => $default,
        }
    };
}

macro_rules! wrapper {
    ($(#[$doc:meta])* $name:ident($table:ident)) => {
        $(#[$doc])*
        pub struct $name($table);

        impl $name {
            /// Copies the table.
            ///
            /// # Safety
            /// As for the table's `load`. Its callbacks must do what the header
            /// says, on the threads it names, for as long as this value lives.
            pub unsafe fn new(table: *const $table) -> Result<Self, TableError> {
                // SAFETY: the caller's promise.
                unsafe { $table::load(table) }.map(Self)
            }
        }
    };
}
wrapper!(
    /// A [`Window`] written in C.
    CWindow(CWindowTable)
);
wrapper!(
    /// An [`Input`] written in C.
    CInput(CInputTable)
);
wrapper!(
    /// An [`AudioOut`] written in C.
    CAudioOut(CAudioTable)
);
wrapper!(
    /// [`Paths`] written in C. An empty answer means "none".
    CPaths(CPathsTable)
);
wrapper!(
    /// An [`Overlay`] written in C.
    COverlay(COverlayTable)
);

// SAFETY: the header asks for callbacks that any thread may call at any time.
unsafe impl Send for CInput {}
// SAFETY: as above.
unsafe impl Sync for CInput {}
// SAFETY: the header asks for callbacks that do not depend on the thread. One
// thread at a time calls them.
unsafe impl Send for CAudioOut {}

impl CNativeWindow {
    /// The Rust form. `None` for an unknown kind.
    pub fn to_rust(self) -> Option<NativeWindow> {
        Some(match self.kind {
            0 => NativeWindow::None,
            1 => NativeWindow::AppKit { view: self.a },
            2 => NativeWindow::Win32 { hwnd: self.a, hinstance: self.b },
            3 => NativeWindow::X11 { display: self.a, window: self.id },
            4 => NativeWindow::Wayland { display: self.a, surface: self.b },
            5 => NativeWindow::Sdl2 { window: self.a },
            _ => return None,
        })
    }
}

impl CEvent {
    /// The Rust form. `None` for a kind or a code that does not exist.
    pub fn to_rust(self) -> Option<Event> {
        let on = self.on != 0;
        Some(match self.kind {
            0 => Event::Quit,
            1 => Event::Resized { width: self.code, height: self.height },
            2 => Event::Focus(on),
            3 => Event::Key { usage: u16::try_from(self.code).ok()?, down: on, repeat: self.repeat != 0 },
            4 => Event::MouseButton { button: u8::try_from(self.code).ok()?, down: on },
            5 => Event::Wheel { ticks: self.ticks },
            _ => return None,
        })
    }
}

struct Sink<'a> {
    events: &'a mut dyn FnMut(Event),
    panic: Option<Box<dyn std::any::Any + Send>>,
}

unsafe extern "C" fn on_event(ctx: *mut c_void, event: *const CEvent) {
    // SAFETY: `ctx` is the `Sink` of the `pump` that is running, which holds no
    // other reference to it. `event` is valid during the call.
    let (sink, event) = unsafe { (&mut *ctx.cast::<Sink<'_>>(), event.as_ref()) };
    let Some(event) = event.and_then(|e| e.to_rust()) else { return };
    if sink.panic.is_none() {
        sink.panic = catch_unwind(AssertUnwindSafe(|| (sink.events)(event))).err();
    }
}

impl Window for CWindow {
    fn native_handle(&self) -> NativeWindow {
        let null = core::ptr::null_mut();
        let mut w = CNativeWindow { kind: 0, a: null, b: null, id: 0 };
        call!(self.native_handle(&raw mut w) or ());
        w.to_rust().unwrap_or_default()
    }
    fn drawable_size(&self) -> (u32, u32) {
        let (mut w, mut h) = (0, 0);
        call!(self.drawable_size(&raw mut w, &raw mut h) or ());
        (w, h)
    }
    fn refresh_hz(&self) -> Option<f32> {
        Some(call!(self.refresh_hz() or 0.0)).filter(|hz| hz.is_finite() && *hz > 0.0)
    }
    fn set_fullscreen(&mut self, on: bool) {
        call!(self.set_fullscreen(c_int::from(on)) or ());
    }
    fn pump(&mut self, events: &mut dyn FnMut(Event)) -> bool {
        let mut sink = Sink { events, panic: None };
        let go_on = call!(self.pump(on_event, (&raw mut sink).cast()) or 1) != 0;
        // It waited here while C was on the stack.
        if let Some(panic) = sink.panic {
            resume_unwind(panic);
        }
        go_on
    }
}

/// Asks for a text until the buffer is large enough.
fn read_text(mut ask: impl FnMut(*mut c_char, usize) -> usize) -> String {
    let mut buffer = vec![0u8; 256];
    // The text may grow between two calls, but not forever.
    for _ in 0..4 {
        let need = ask(buffer.as_mut_ptr().cast(), buffer.len());
        if need < buffer.len() {
            buffer.truncate(need);
            return String::from_utf8_lossy(&buffer).into_owned();
        }
        if need > 1 << 20 {
            break;
        }
        buffer = vec![0u8; need + 1];
    }
    String::new()
}

impl Input for CInput {
    fn key_down(&self, usage: u16) -> bool {
        call!(self.key_down(usage) or 0) != 0
    }
    fn button_down(&self, button: u8) -> bool {
        call!(self.button_down(button) or 0) != 0
    }
    fn take_mouse_delta(&self) -> (f32, f32) {
        let (mut x, mut y) = (0.0, 0.0);
        call!(self.take_mouse_delta(&raw mut x, &raw mut y) or ());
        (x, y)
    }
    fn set_pointer_captured(&self, on: bool) {
        call!(self.set_pointer_captured(c_int::from(on)) or ());
    }
    /// Falls back to the name on a US keyboard.
    fn key_name(&self, usage: u16) -> String {
        let name = read_text(|p, n| call!(self.key_name(usage, p, n) or 0));
        if name.is_empty() {
            crate::controls::usb_name(usage).map_or_else(|| format!("Key {usage}"), str::to_owned)
        } else {
            name
        }
    }
}

impl AudioOut for CAudioOut {
    fn submit(&mut self, block: &[f32; AUDIO_FRAMES * AUDIO_CHANNELS]) {
        call!(self.submit(block.as_ptr()) or ());
    }
    fn queued_frames(&self) -> u32 {
        call!(self.queued_frames() or 0)
    }
}

impl Paths for CPaths {
    fn game_dir(&self) -> Option<PathBuf> {
        Some(read_text(|p, n| call!(self.game_dir(p, n) or 0))).filter(|s| !s.is_empty()).map(PathBuf::from)
    }
    fn pick_game_dir(&self) -> Option<PathBuf> {
        // Asked once, with room for any path: every call opens a dialog.
        let mut buffer = vec![0u8; 32 << 10];
        let need = call!(self.pick_game_dir(buffer.as_mut_ptr().cast(), buffer.len()) or 0);
        if need == 0 || need >= buffer.len() {
            return None;
        }
        buffer.truncate(need);
        String::from_utf8(buffer).ok().map(PathBuf::from)
    }
    fn resources(&self) -> PathBuf {
        read_text(|p, n| call!(self.resources(p, n) or 0)).into()
    }
    fn saves(&self) -> PathBuf {
        read_text(|p, n| call!(self.saves(p, n) or 0)).into()
    }
    fn cache(&self) -> PathBuf {
        read_text(|p, n| call!(self.cache(p, n) or 0)).into()
    }
    fn logs(&self) -> PathBuf {
        read_text(|p, n| call!(self.logs(p, n) or 0)).into()
    }
}

impl Overlay for COverlay {
    fn set_items(&mut self, items: &[MenuItem]) {
        let text = |s: &str| CString::new(s.replace('\0', "")).unwrap_or_default();
        let texts: Vec<_> = items.iter().map(|i| (text(i.menu), text(&i.label))).collect();
        let list: Vec<_> = items
            .iter()
            .zip(&texts)
            .map(|(i, (menu, label))| {
                let (kind, checked) = match i.kind {
                    MenuKind::Heading => (0, false),
                    MenuKind::Separator => (1, false),
                    MenuKind::Action => (2, false),
                    MenuKind::Check(on) => (3, on),
                    MenuKind::Choice(on) => (4, on),
                };
                CMenuItem {
                    id: i.id,
                    kind,
                    menu: menu.as_ptr(),
                    label: label.as_ptr(),
                    checked: checked.into(),
                    enabled: i.enabled.into(),
                    shortcut: i.shortcut,
                }
            })
            .collect();
        call!(self.set_items(list.as_ptr(), list.len()) or ());
    }
    fn open_controls(&mut self) {
        call!(self.open_controls() or ());
    }
    fn play_cue(&mut self, on: bool) {
        call!(self.play_cue(c_int::from(on)) or ());
    }
}

/// `shattered_platform`: the five tables of one system. A NULL one is missing.
#[derive(Clone, Copy)]
#[repr(C)]
#[allow(missing_docs)]
pub struct CPlatform {
    pub window: *const CWindowTable,
    pub input: *const CInputTable,
    pub audio: *const CAudioTable,
    pub paths: *const CPathsTable,
    pub overlay: *const COverlayTable,
}

/// Checks the tables of a system's file. NULL if all are there and whole, else
/// what is wrong with the first one that is not. A static text.
///
/// # Safety
/// `platform` must be NULL or valid, and so must every table in it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_platform_check(platform: *const CPlatform) -> *const c_char {
    // SAFETY: the caller's promise.
    let Some(p) = (unsafe { platform.as_ref() }) else { return c"no platform".as_ptr() };
    macro_rules! check {
        ($($field:ident: $table:ident),*) => {
            $(
                // SAFETY: the caller's promise.
                if let Err(e) = unsafe { $table::load(p.$field) } {
                    let text: &'static CStr = match e {
                        TableError::Null => concat_cstr!(stringify!($field), ": no table"),
                        TableError::TooSmall => concat_cstr!(stringify!($field), ": built with an older header"),
                        TableError::Missing(_) => concat_cstr!(stringify!($field), ": a callback is NULL"),
                    };
                    return text.as_ptr();
                }
            )*
        };
    }
    macro_rules! concat_cstr {
        ($($part:expr),*) => {
            const { match CStr::from_bytes_with_nul(concat!($($part),*, "\0").as_bytes()) { Ok(s) => s, Err(_) => c"" } }
        };
    }
    check!(window: CWindowTable, input: CInputTable, audio: CAudioTable, paths: CPathsTable, overlay: COverlayTable);
    core::ptr::null()
}
