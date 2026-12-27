//! Handwritten replacements for the SPU jobs of Shattered Port.
//!
//! Seventeen jobs: all that the game has. Each gives the same bytes as the recompiled
//! job. `docs/wave3_spurs_jobs.md` is the specification of the first one, and has a line
//! on six of the others; `docs/wave3_spurs_remaining.md` is that of the next five, and
//! `docs/wave3_spurs_final5.md` that of the last five. The module of a job says what it
//! found out.
//!
//! | Module | Contents |
//! |---|---|
//! | [`math`] | SPU single precision, and the [`math::Arith`] every kernel is written against |
//! | [`simd_aarch64`] | The same arithmetic in NEON registers |
//! | [`transfer`], [`ring`], [`rsx_words`] | What jobs share: transfers, output ring and command holes, RSX commands |
//! | [`transform`], [`skinning`], [`vertex`], [`cull`] | The kernels of 84AB28AB |
//! | [`job_84ab28ab`] | Draws one mesh |
//! | [`fragment_program`], [`job_f65b77dd`] | Puts constants into a fragment program |
//! | [`visibility`], [`job_2fed1caa`] | Tests bodies against views |
//! | [`job_491c48d0`] | Copies memory |
//! | [`job_8ba47f48`], [`job_1744c81f`], [`job_659a236b`] | Store a word, count a job, count a guard down |
//! | [`inflate`], [`job_106d6dd6`] | Inflates a block of a package |
//! | `command_writer`, `render_state`, `draw_builder`, [`job_52340253`], [`job_fd5b897d`] | Makes commands, and the jobs that finish them |
//! | `vector`, `particles`, [`job_16900ed7`], [`job_989f9a66`] | Moves particles, and makes sprites of them |
//! | `single`, [`job_4928f3bb`], [`job_9811847f`] | Moves a trail, and draws it |
//! | `joint`, [`job_9fde3ad8`], [`job_be9f0b01`] | Makes a pose of a clip, and one pose of two |
//! | `collision`, `capsule`, `cuboid`, `hull`, [`job_1ed5b24d`] | Finds where shapes touch triangles |
//! | [`host`], [`guest`], [`ffi`] | What is outside of a local store, guest memory, and the C interface |
//!
//! `unsafe` is in three modules only: `simd_aarch64`, `guest` and `ffi`.
#![deny(unsafe_code)]

mod capsule;
mod collision;
mod command_writer;
mod cuboid;
pub mod cull;
mod draw_builder;
mod fault;
pub mod ffi;
pub mod fragment_program;
pub mod guest;
pub mod host;
mod hull;
pub mod inflate;
pub mod job_106d6dd6;
pub mod job_16900ed7;
pub mod job_1744c81f;
pub mod job_1ed5b24d;
pub mod job_2fed1caa;
pub mod job_491c48d0;
pub mod job_4928f3bb;
pub mod job_52340253;
pub mod job_659a236b;
pub mod job_84ab28ab;
pub mod job_8ba47f48;
pub mod job_9811847f;
pub mod job_989f9a66;
pub mod job_9fde3ad8;
pub mod job_be9f0b01;
pub mod job_f65b77dd;
pub mod job_fd5b897d;
mod joint;
pub mod local_store;
pub mod math;
mod particles;
mod render_state;
pub mod ring;
pub mod rsx_words;
#[cfg(all(target_arch = "aarch64", feature = "neon"))]
pub mod simd_aarch64;
mod single;
pub mod skinning;
pub mod transfer;
pub mod transform;
mod vector;
pub mod vertex;
pub mod visibility;

/// Whether a deliberate error is switched on. Never, here: the tests
/// `faults` and `six_faults` compile these modules again with one that can be.
#[inline(always)]
const fn injected(_: fault::Fault) -> bool {
    false
}
