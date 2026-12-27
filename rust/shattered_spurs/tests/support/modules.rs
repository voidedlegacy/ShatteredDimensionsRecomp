// A second copy of the library's modules, in which one deliberate error at a time can
// be switched on. `faults.rs` and `six_faults.rs` include this.

#[path = "../../src/capsule.rs"]
mod capsule;
#[path = "../../src/collision.rs"]
mod collision;
#[path = "../../src/command_writer.rs"]
mod command_writer;
#[path = "../../src/cuboid.rs"]
mod cuboid;
#[path = "../../src/cull.rs"]
mod cull;
#[path = "../../src/draw_builder.rs"]
mod draw_builder;
#[path = "../../src/fault.rs"]
mod fault;
#[path = "../../src/fragment_program.rs"]
mod fragment_program;
#[path = "../../src/guest.rs"]
mod guest;
#[path = "../../src/host.rs"]
mod host;
#[path = "../../src/hull.rs"]
mod hull;
#[path = "../../src/inflate.rs"]
mod inflate;
#[path = "../../src/job_106d6dd6.rs"]
mod job_106d6dd6;
#[path = "../../src/job_16900ed7.rs"]
mod job_16900ed7;
#[path = "../../src/job_1744c81f.rs"]
mod job_1744c81f;
#[path = "../../src/job_1ed5b24d.rs"]
mod job_1ed5b24d;
#[path = "../../src/job_2fed1caa.rs"]
mod job_2fed1caa;
#[path = "../../src/job_491c48d0.rs"]
mod job_491c48d0;
#[path = "../../src/job_4928f3bb.rs"]
mod job_4928f3bb;
#[path = "../../src/job_52340253.rs"]
mod job_52340253;
#[path = "../../src/job_659a236b.rs"]
mod job_659a236b;
#[path = "../../src/job_84ab28ab.rs"]
mod job_84ab28ab;
#[path = "../../src/job_8ba47f48.rs"]
mod job_8ba47f48;
#[path = "../../src/job_9811847f.rs"]
mod job_9811847f;
#[path = "../../src/job_989f9a66.rs"]
mod job_989f9a66;
#[path = "../../src/job_9fde3ad8.rs"]
mod job_9fde3ad8;
#[path = "../../src/job_be9f0b01.rs"]
mod job_be9f0b01;
#[path = "../../src/job_f65b77dd.rs"]
mod job_f65b77dd;
#[path = "../../src/job_fd5b897d.rs"]
mod job_fd5b897d;
#[path = "../../src/joint.rs"]
mod joint;
#[path = "../../src/local_store.rs"]
mod local_store;
#[path = "../../src/math.rs"]
mod math;
#[path = "../../src/particles.rs"]
mod particles;
#[path = "../../src/render_state.rs"]
mod render_state;
#[path = "../../src/ring.rs"]
mod ring;
#[path = "../../src/rsx_words.rs"]
mod rsx_words;
#[cfg(all(target_arch = "aarch64", feature = "neon"))]
#[path = "../../src/simd_aarch64.rs"]
mod simd_aarch64;
#[path = "../../src/single.rs"]
mod single;
#[path = "../../src/skinning.rs"]
mod skinning;
#[path = "../../src/transfer.rs"]
mod transfer;
#[path = "../../src/transform.rs"]
mod transform;
#[path = "../../src/vector.rs"]
mod vector;
#[path = "../../src/vertex.rs"]
mod vertex;
#[path = "../../src/visibility.rs"]
mod visibility;
mod imp {
    pub(crate) use crate::*;
}

thread_local! {
    static CURRENT: std::cell::Cell<Option<fault::Fault>> = const { std::cell::Cell::new(None) };
}
/// What the modules above ask instead of the library's constant.
fn injected(fault: fault::Fault) -> bool {
    CURRENT.get() == Some(fault)
}
/// Runs `f` with an error switched on.
fn with<T>(fault: Option<fault::Fault>, f: impl FnOnce() -> T) -> T {
    CURRENT.set(fault);
    let result = f();
    CURRENT.set(None);
    result
}
