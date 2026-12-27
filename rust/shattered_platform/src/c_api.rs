//! C functions for the port: key codes, controls, folders and the pipeline list.
//! Declared in `include/shattered_platform.h`, which has the documentation.
//!
//! SAFETY for all of them: pointers must be NULL or valid for the length that
//! comes with them, and output buffers must not overlap inputs. NULL is refused.

use crate::controls::{self, ControlsError};
use crate::pipeline_cache::{CacheError, PipelineCache, PipelineRecord, Stage};
use crate::platform::{Paths, StandardPaths};
use crate::render::{Format, RenderState, Topology, VertexLayout};
use core::ffi::{CStr, c_char, c_int};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

/// The answer to a call that panicked or got a NULL it cannot use.
const FAILED: c_int = -1;

fn guarded<R>(failed: R, f: impl FnOnce() -> R) -> R {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(failed)
}

/// # Safety
/// `ptr` must be NULL or valid for `len` bytes.
unsafe fn bytes<'a>(ptr: *const u8, len: usize) -> Option<&'a [u8]> {
    if len == 0 {
        return Some(&[]);
    }
    if ptr.is_null() || len > isize::MAX as usize {
        return None;
    }
    // SAFETY: checked above, the rest is the caller's promise.
    Some(unsafe { core::slice::from_raw_parts(ptr, len) })
}

/// Copies a text with a NUL behind it if both fit. Returns the length without
/// the NUL in any case.
///
/// # Safety
/// `out` must be NULL or valid for `cap` bytes.
unsafe fn put(text: &[u8], out: *mut u8, cap: usize) -> usize {
    if !out.is_null() && text.len() < cap {
        // SAFETY: it fits, NUL included.
        unsafe {
            out.copy_from_nonoverlapping(text.as_ptr(), text.len());
            out.add(text.len()).write(0);
        }
    }
    text.len()
}

/// USB HID usage of a macOS key code, or 0.
#[unsafe(no_mangle)]
pub extern "C" fn shattered_key_mac_to_usb(vk: u16) -> u16 {
    controls::mac_to_usb(vk).unwrap_or(0)
}

/// macOS key code of a USB HID usage, or 0xFFFF. 0 is the A key.
#[unsafe(no_mangle)]
pub extern "C" fn shattered_key_usb_to_mac(usage: u16) -> u16 {
    controls::usb_to_mac(usage).unwrap_or(u16::MAX)
}

fn controls_code(e: &ControlsError) -> c_int {
    match e {
        ControlsError::Json(_) | ControlsError::NotAnObject => -2,
        ControlsError::BadVersion | ControlsError::Newer(_) => -3,
        ControlsError::Io(_) => -4,
    }
}

/// Converts the text of a controls file.
///
/// # Safety
/// See the module.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_controls_migrate(
    json: *const u8, len: usize, out: *mut u8, cap: usize, out_len: *mut usize,
) -> c_int {
    guarded(FAILED, || {
        // SAFETY: the caller's promise.
        let Some(text) = (unsafe { bytes(json, len) }) else { return FAILED };
        let Ok(text) = core::str::from_utf8(text) else { return -2 };
        match controls::migrate(text) {
            Err(e) => controls_code(&e),
            Ok(m) => {
                // SAFETY: the caller's promise.
                unsafe {
                    let need = put(m.text.as_bytes(), out, cap);
                    if let Some(out_len) = out_len.as_mut() {
                        *out_len = need;
                    }
                }
                c_int::from(m.changed)
            }
        }
    })
}

/// Converts a controls file in place.
///
/// # Safety
/// `path` must be NULL or a NUL-terminated text.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_controls_migrate_file(path: *const c_char) -> c_int {
    guarded(FAILED, || {
        if path.is_null() {
            return FAILED;
        }
        // SAFETY: the caller's promise.
        let Ok(path) = unsafe { CStr::from_ptr(path) }.to_str() else { return FAILED };
        match controls::migrate_file(Path::new(path)) {
            Ok(m) => c_int::from(m.changed),
            Err(e) => controls_code(&e),
        }
    })
}

/// One of the usual folders and files of this process as UTF-8.
///
/// # Safety
/// See the module.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_standard_path(which: u32, out: *mut c_char, cap: usize) -> usize {
    guarded(0, || {
        let Some(p) = StandardPaths::of_this_process() else { return 0 };
        let path = match which {
            0 => p.config.clone(),
            1 => p.data.clone(),
            2 => p.cache.clone(),
            3 => p.logs.clone(),
            4 => p.resources.clone(),
            5 => p.saves(),
            6 => p.controls_file.clone(),
            7 => p.settings_file(),
            8 => p.log_file(),
            9 => p.previous_log_file(),
            _ => return 0,
        };
        let Some(text) = path.to_str() else { return 0 };
        // SAFETY: the caller's promise.
        unsafe { put(text.as_bytes(), out.cast(), cap) }
    })
}

fn cache_code(e: CacheError) -> c_int {
    match e {
        CacheError::BadMagic => -2,
        CacheError::BadVersion(_) => -3,
        CacheError::Truncated => -4,
        CacheError::BadChecksum => -5,
        CacheError::BadKind(_) => -6,
        CacheError::BadProgram => -7,
        CacheError::BadPipeline => -8,
        CacheError::MissingProgram(_) => -9,
        CacheError::HashCollision(_) => -10,
    }
}

/// An empty pipeline list. Free it with `shattered_rpc2_free`.
#[unsafe(no_mangle)]
pub extern "C" fn shattered_rpc2_new() -> *mut PipelineCache {
    guarded(core::ptr::null_mut(), || Box::into_raw(Box::new(PipelineCache::new())))
}

/// Frees a list. NULL is fine.
///
/// # Safety
/// `list` must be NULL or come from this module, once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_rpc2_free(list: *mut PipelineCache) {
    if !list.is_null() {
        // SAFETY: made by `Box::into_raw`.
        drop(unsafe { Box::from_raw(list) });
    }
}

/// Reads a file's bytes up to the first damaged record.
///
/// # Safety
/// See the module.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_rpc2_read(
    data: *const u8, len: usize, strict: c_int, good_len: *mut usize, error: *mut c_int,
) -> *mut PipelineCache {
    guarded(core::ptr::null_mut(), || {
        // SAFETY: the caller's promise.
        let (data, good_len, error) = unsafe { (bytes(data, len), good_len.as_mut(), error.as_mut()) };
        let result = match data {
            None => Err(FAILED),
            Some(d) if strict != 0 => PipelineCache::from_bytes(d).map(|l| (l, d.len())).map_err(cache_code),
            Some(d) => PipelineCache::recover(d).map_err(cache_code),
        };
        let (list, used, code) = match result {
            Ok((list, used)) => (Box::into_raw(Box::new(list)), used, 0),
            Err(code) => (core::ptr::null_mut(), 0, code),
        };
        if let Some(out) = good_len {
            *out = used;
        }
        if let Some(out) = error {
            *out = code;
        }
        list
    })
}

/// Adds a program and returns its hash, or 0.
///
/// # Safety
/// See the module. `list` must come from this module.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_rpc2_add_program(
    list: *mut PipelineCache, stage: u32, hlsl: *const c_char, len: usize,
) -> u64 {
    guarded(0, || {
        // SAFETY: the caller's promise.
        let (list, text) = unsafe { (list.as_mut(), bytes(hlsl.cast(), len)) };
        let (Some(list), Some(text), Some(stage)) = (list, text, Stage::from_raw(stage)) else { return 0 };
        list.add_program(stage, text).unwrap_or(0)
    })
}

/// Adds a pipeline.
///
/// # Safety
/// See the module. `list` must come from this module.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_rpc2_add_pipeline(
    list: *mut PipelineCache, vertex: u64, fragment: u64, state: *const RenderState, layout: *const VertexLayout,
    stride: u32, target_format: u32, target_count: u32, topology: u32,
) -> c_int {
    guarded(FAILED, || {
        // SAFETY: the caller's promise. Both structures are plain numbers.
        let (list, state, layout) = unsafe { (list.as_mut(), state.as_ref(), layout.as_ref()) };
        let (Some(list), Some(&state), Some(&layout)) = (list, state, layout) else { return FAILED };
        let (Some(target_format), Some(topology)) = (Format::from_raw(target_format), Topology::from_raw(topology)) else {
            return cache_code(CacheError::BadPipeline);
        };
        let record =
            PipelineRecord { vertex, fragment, state, layout, stride, target_format, target_count, topology };
        list.add_pipeline(&record).map_or_else(cache_code, c_int::from)
    })
}

/// What the file does not have yet. Valid until the next call for this list.
///
/// # Safety
/// `list` must be NULL or come from this module; `len` must be NULL or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_rpc2_take_new(list: *mut PipelineCache, len: *mut usize) -> *const u8 {
    guarded(core::ptr::null(), || {
        // SAFETY: the caller's promise.
        let (Some(list), Some(len)) = (unsafe { (list.as_mut(), len.as_mut()) }) else { return core::ptr::null() };
        let new = list.take_new();
        *len = new.len();
        new.as_ptr()
    })
}

/// How many pipelines the list holds.
///
/// # Safety
/// `list` must be NULL or come from this module.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_rpc2_pipeline_count(list: *const PipelineCache) -> usize {
    // SAFETY: the caller's promise.
    unsafe { list.as_ref() }.map_or(0, |l| l.pipelines().len())
}

/// Reads one pipeline back. Every output is needed.
///
/// # Safety
/// `list` must come from this module; the outputs must be NULL or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_rpc2_pipeline(
    list: *const PipelineCache, index: usize, hashes: *mut u64, state: *mut RenderState, layout: *mut VertexLayout,
    numbers: *mut u32,
) -> c_int {
    // SAFETY: the caller's promise.
    let Some(p) = (unsafe { list.as_ref() }).and_then(|l| l.pipelines().get(index)) else { return FAILED };
    if hashes.is_null() || state.is_null() || layout.is_null() || numbers.is_null() {
        return FAILED;
    }
    // SAFETY: not NULL, and as large as the header asks for.
    unsafe {
        hashes.cast::<[u64; 2]>().write([p.vertex, p.fragment]);
        state.write(p.state);
        layout.write(p.layout);
        numbers.cast::<[u32; 4]>().write([p.stride, p.target_format as u32, p.target_count, p.topology as u32]);
    }
    0
}

/// The text of a program, without a NUL behind it. Valid until the list changes.
///
/// # Safety
/// `list` must be NULL or come from this module; `len` must be NULL or valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn shattered_rpc2_program(
    list: *const PipelineCache, stage: u32, hash: u64, len: *mut usize,
) -> *const c_char {
    // SAFETY: the caller's promise.
    let (Some(list), Some(len)) = (unsafe { (list.as_ref(), len.as_mut()) }) else { return core::ptr::null() };
    match Stage::from_raw(stage).and_then(|s| list.program(s, hash)) {
        Some(text) => {
            *len = text.len();
            text.as_ptr().cast()
        }
        None => core::ptr::null(),
    }
}
