//! Handwritten Rust replacements for the game's recompiled functions.
//!
//! - [`guest`]: safe access to guest memory, and the PPU register file.
//! - [`strings`], [`blocks`]: the C library the game links statically.
//! - [`gamelogic`]: small GameLogic.sprx helpers, on plain values.
//! - [`health`]: health bars, and the manager of the hero's.
//! - [`camera`]: the cameras: angles, distances, following, aiming, their frames.
//! - [`combat`]: who takes how much damage, and what the level counts of it.
//! - [`messaging`]: states of objects, the combo scorer and its meter.
//! - [`input`]: which buttons and sticks do what, and how much.
//! - [`progression`]: challenges, upgrades, costumes and the gallery.
//! - [`audio`]: gains, panning, pitch and fades, before Sony's mixer.
//! - [`audio_mgr`]: starting, running and ending the audio, and its mixer's PPU side.
//! - [`audio_backend`]: the rings the mixer writes to, and the way from there to a
//!   device. New code that the port does not use yet.
//! - [`streaming`]: the zones of a level, checkpoints, and starting again.
//! - [`caller`]: how the cameras, the input and combat call the rest of the game.
//! - [`clock`]: how long the last frame took.
//! - [`pad`]: controller state to axis values.
//! - [`float`]: PPU arithmetic where NaNs matter.
//! - [`ffi`]: the C ABI in `rust/include/shattered_rust.h`.
//! - [`spurs`]: the SPU jobs, a crate of their own with a C ABI of its own.
//!
//! Only [`guest`] and [`ffi`] contain `unsafe`.
//!
//! Most of these take their arguments from the registers and leave theirs behind
//! exactly as the original does, scratch registers included. No caller should
//! need those; it makes "no difference at all" the test (see `rust/differential`).
//! The health manager, [`audio`], [`audio_mgr`], [`camera`], [`combat`], [`input`],
//! [`messaging`], [`progression`] and [`streaming`] leave scratch registers alone.

pub mod audio;
pub mod audio_backend;
pub mod audio_mgr;
pub mod blocks;
pub mod caller;
pub mod camera;
pub mod clock;
pub mod combat;
pub mod ffi;
pub mod float;
pub mod gamelogic;
pub mod guest;
pub mod health;
pub mod input;
pub mod messaging;
pub mod pad;
pub mod progression;
pub mod streaming;
pub mod strings;

/// The SPU jobs. Naming the crate here is what puts its C functions
/// (`shattered_spurs.h`) into this library, which is the only one the port links: two
/// Rust libraries in one program would each bring the standard library.
pub use shattered_spurs as spurs;
