//! Compiles the recompiled jobs for the differential tests and the benchmarks.
//!
//! The recompiler's output is made from the game, so it is never in the
//! repository. It is compiled from the local copy, with the port's flags, and
//! linked to tests and benchmarks only: never into the library. Without a local
//! copy those tests are ignored, and say so.
//!
//! Overrides: `SPURS_JOBS_DIR`, `PS3RECOMP_DIR` (as in port/CMakeLists.txt), `CC`.
//! Without the second, a runtime that knows `SPU_FLOAT_RZ` is preferred.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

const JOBS: [&str; 17] = [
    "84AB28ABEF1E4A21", "8BA47F484E132159", "1744C81F428BDBC3", "659A236BCFC590AA", "491C48D07270C793", "F65B77DD2E07DE88",
    "2FED1CAA52E7242F", "106D6DD68BC02B5F", "5234025349DF0019", "16900ED71ADEE8FB", "989F9A6695EF5333", "9811847F86E76455",
    "FD5B897D86EC5628", "4928F3BBDBAC320E", "BE9F0B01B96E74CD", "9FDE3AD8DBE5FF8C", "1ED5B24DFAC008C2",
];
/// What the runtime's header has if it can run a job in the truncating mode.
const FLAG: &str = "int g_spu_float_rz;";

fn main() {
    println!("cargo::rustc-check-cfg=cfg(have_recompiled)");
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=tests/oracle/oracle.h");
    println!("cargo::rerun-if-changed=include/shattered_spurs.h");
    println!("cargo::rerun-if-env-changed=CC");
    // The original is only of use where the tests can run.
    if env::var("TARGET") != env::var("HOST") {
        return;
    }
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../..");
    let jobs = directory("SPURS_JOBS_DIR", root.join("port/spurs_jobs"));
    let knows_flag = |runtime: &Path| fs::read_to_string(runtime.join("runtime/spu/spu_helpers.h")).is_ok_and(|text| text.contains(FLAG));
    let runtimes = ["run/phase2/ps3recomp", "third_party/ps3recomp"].map(|path| root.join(path));
    let default = runtimes.iter().find(|runtime| knows_flag(runtime)).unwrap_or(&runtimes[1]);
    let runtime = directory("PS3RECOMP_DIR", default.clone());
    let has_flag = knows_flag(&runtime);
    let runtime = runtime.join("runtime/spu");

    let sources = JOBS.map(|job| jobs.join(format!("job_{job}/spu_recomp.c")));
    let images = JOBS.map(|job| jobs.join(format!("job_{job}/image.elf")));
    for file in sources.iter().chain(&images).chain(&[runtime.join("spu_helpers.h")]) {
        println!("cargo::rerun-if-changed={}", file.display());
        if !file.exists() {
            println!("cargo::warning=no {}: the comparisons with the recompiled jobs are ignored", file.display());
            return;
        }
    }

    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let wrapper = out.join("oracle.c");
    fs::write(&wrapper, "#include \"oracle.h\"\n").unwrap();
    let files = sources.iter().zip(JOBS).chain([(&wrapper, "oracle")]);
    let compilers: Vec<_> = files
        .map(|(source, name)| {
            let object = out.join(format!("{name}.o"));
            for kind in ["tests", "benches"] {
                println!("cargo::rustc-link-arg-{kind}={}", object.display());
            }
            let mut command = Command::new(env::var("CC").unwrap_or("cc".into()));
            command
                .args(["-O2", "-DSPU_USE_DISPATCH_MT", "-fno-strict-aliasing", "-fwrapv", "-w", "-c"])
                .arg(format!("-DHAS_FLOAT_RZ_FLAG={}", u8::from(has_flag)))
                .arg("-I").arg(&runtime)
                .arg("-I").arg(manifest.join("tests/oracle"))
                .arg("-I").arg(manifest.join("include"))
                .arg(source)
                .arg("-o").arg(&object);
            let child = command.spawn().unwrap_or_else(|e| panic!("{command:?}: {e}"));
            (command, child)
        })
        .collect();
    for (command, mut child) in compilers {
        assert!(child.wait().unwrap().success(), "{command:?} failed");
    }
    println!("cargo::rustc-env=RECOMPILED_JOBS={}", jobs.canonicalize().unwrap().display());
    println!("cargo::rustc-env=RECOMPILED_KNOWS_FLOAT_RZ={}", u8::from(has_flag));
    println!("cargo::rustc-cfg=have_recompiled");
}

fn directory(variable: &str, default: PathBuf) -> PathBuf {
    println!("cargo::rerun-if-env-changed={variable}");
    env::var_os(variable).map_or(default, PathBuf::from)
}
