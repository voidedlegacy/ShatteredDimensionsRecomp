//! The boundary between the shared game code and one system's graphics, window,
//! input, sound and folders. Design: `docs/wave3_renderer_crossplatform.md`.
//!
//! - [`render`]: the [`render::RenderBackend`] trait and its data.
//! - [`render_ffi`]: adapters to and from the C interface `rsx_draw_backend`.
//! - [`platform`]: window, input, sound, folders, menus, settings.
//! - [`platform_ffi`]: the same traits on top of C function tables.
//! - [`controls`]: key codes and `controls.json`.
//! - [`pipeline_cache`]: the neutral pipeline list, `RPC2`.
//!
//! `unsafe` appears only in the two `_ffi` modules and in [`c_api`].

pub mod c_api;
pub mod controls;
pub mod json;
pub mod pipeline_cache;
pub mod platform;
pub mod platform_ffi;
pub mod render;
pub mod render_ffi;
