//! Compiles the original recompiled functions for the differential tests.
//!
//! The recompiler's output is made from the game, so it is never in the
//! repository. Each function is cut out of the local copy into `OUT_DIR` and
//! compiled there with the flags the port uses. Without a local copy the tests
//! are ignored, and say so.
//!
//! Overrides: `RECOMP_DIR`, `PS3RECOMP_DIR` (as in port/CMakeLists.txt),
//! `GAMELOGIC_RECOMP_DIR`, `CXX`, `AR`, and `GAMELOGIC_IMAGE`: the module as it is
//! in memory. The originals of the challenges and of streaming read their constants and jump tables from
//! it, so without a local copy only those tests are ignored. The cameras need it too, and `EBOOT_IMAGE`,
//! the decrypted EBOOT: its powers, sine and cosine have their tables in there. The audio only needs that one.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

/// The functions under test: the EBOOT's, then GameLogic.sprx's.
const EBOOT: [&str; 93] = [
    "func_004BDE18", "func_0024C718", "func_004BA4AC", "func_004DECCC", "func_004DEDA0", "func_004D522C",
    "func_004D5640", "func_004D50D8", "func_004D547C", "func_004BF8EC", "func_00474FF0", "func_002ACB48",
    // acosf, cosf, sinf and sqrtf, and what those call.
    "func_0049D4F0", "func_004A3510", "func_004AD6A4", "func_004AD8C8", "func_004A64EC", "func_004A6638",
    "func_004A6724", "func_004A6760", "func_004A79B4", "func_004AF85C", "func_004B0118", "func_004B0184",
    "func_004B0AA0", "func_004B7814", "func_004C10A0", "func_004C11A4", "func_004C142C",
    // The audio's.
    "func_00094768", "func_000947E0", "func_00073218", "func_000738B8", "func_00073848", "func_000720C0",
    "func_00081AA4", "func_00071F50", "func_0007E868", "func_0008A7C0", "func_003E5130", "func_0007CD98",
    "func_0007CF10", "func_0007ECC8", "func_0007D238", "func_0007D2D0", "func_0007D3C0", "func_0007D470",
    "func_0007D500", "func_00077768", "func_0008AAD8", "func_003E519C", "func_0007E4D8", "func_0007E3B8",
    "func_0006F5D0", "func_0006F4B4", "func_0006F388", "func_000709E0", "func_00070968", "func_00087A04",
    "func_00089C94", "func_00089CB4", "func_00089CD4", "func_00089CF4", "func_00089D14", "func_00089D34",
    "func_00089E8C", "func_00096444", "func_0008A02C", "func_00090868", "func_0008DF60", "func_005036BC",
    "func_00503808", "func_0050A160", "func_00510644",
    // AudioMgr's, and those of the mixer that it calls.
    "func_00090380", "func_00090010", "func_00090194", "func_00090314", "func_00090358", "func_00095CF0",
    "func_004FBA78", "func_004FBC60", "func_004FDA6C", "func_004FBF40",
    // What its categories call, and powf.
    "func_00571B00", "func_00571B58", "func_00571BB0", "func_00571C00", "func_00571C58", "func_004AB630",
    "func_004AFFF0", "func_004B02A4", "func_004B07E8",
];
const GAMELOGIC: [&str; 217] = [
    "gl_func_3054AE14", "gl_func_30861958", "gl_func_3075D284", "gl_func_3084EFC0", "gl_func_3087A820",
    // HealthBar, and the two functions that say whether the game is frozen.
    "gl_func_3054ADD8", "gl_func_3054AE4C", "gl_func_3054AE70", "gl_func_3054AF48", "gl_func_3072CD8C", "gl_func_3077DA7C",
    // HealthManager, and a call it makes that does nothing.
    "gl_func_3054C280", "gl_func_3054C528", "gl_func_3054C8E0", "gl_func_3054CEB0", "gl_func_3054D1BC", "gl_func_3054D210",
    "gl_func_3054D5C4", "gl_func_3054DBE4", "gl_func_308F5214",
    // Cameras, a second copy of one of them, and a call that does nothing.
    "gl_func_30874D60", "gl_func_30874EB0", "gl_func_30874EF4", "gl_func_30878E88", "gl_func_30899F98", "gl_func_3087D548",
    "gl_func_308732D4", "gl_func_30873388", "gl_func_308750F4", "gl_func_30879FC0", "gl_func_3087A634", "gl_func_30871F10",
    "gl_func_308FC858", "gl_func_30871860", "gl_func_30881F7C", "gl_func_308FD7B8", "gl_func_30871674", "gl_func_30788DE8",
    // Input managers, and a call that does nothing.
    "gl_func_30753DB8", "gl_func_307550C4", "gl_func_30753E78", "gl_func_30755830", "gl_func_30754C40", "gl_func_30754BC0",
    "gl_func_30754C0C", "gl_func_30752760", "gl_func_30844868", "gl_func_307527A4", "gl_func_30751E58", "gl_func_308433CC",
    "gl_func_30844A98", "gl_func_30754C38",
    // SkillsManager, but for one that is above.
    "gl_func_308F4EA8", "gl_func_308F4FE4", "gl_func_308F63E8", "gl_func_308F6C10", "gl_func_308F6DC0", "gl_func_308F6C74",
    "gl_func_308F6CAC", "gl_func_308F62C0", "gl_func_308F69C4", "gl_func_308F73D0", "gl_func_308F88A4", "gl_func_308F869C",
    "gl_func_308F7008", "gl_func_308F70C8", "gl_func_308F50D4", "gl_func_308F7E1C", "gl_func_308F71E0", "gl_func_308F97E0",
    "gl_func_30427608", "gl_func_308F5430", "gl_func_308F4E40", "gl_func_308F5174", "gl_func_308F5310", "gl_func_308F53BC",
    "gl_func_308F56A4", "gl_func_308F6AB4", "gl_func_308F6B28", "gl_func_308F6B9C", "gl_func_308F6D20",
    // Parts of those that are also there by themselves. Nothing calls them.
    "gl_func_308F505C", "gl_func_308F5290", "gl_func_308F6F24", "gl_func_308F5F40", "gl_func_308F6330", "gl_func_308F6088",
    "gl_func_308F61E8", "gl_func_308F6538",
    // Streaming and checkpoints.
    "gl_func_308BBED0", "gl_func_308BC664", "gl_func_308BBEF8", "gl_func_308BBEB8", "gl_func_308BBF44", "gl_func_3082FEFC",
    "gl_func_3084C9D4", "gl_func_3084D188", "gl_func_3084D8D4", "gl_func_3084D048", "gl_func_3084CE6C", "gl_func_307355D4",
    "gl_func_307341E8", "gl_func_3073384C", "gl_func_307347EC", "gl_func_308BC77C", "gl_func_308BCE08", "gl_func_308BBFE4",
    "gl_func_308BC1CC", "gl_func_308BC29C", "gl_func_30830D4C", "gl_func_308BC594", "gl_func_308BC6A4", "gl_func_3083428C",
    "gl_func_308BBCF0", "gl_func_308BBD64",
    // Parts of those that are also there by themselves, and three they call.
    "gl_func_30732114", "gl_func_3073250C", "gl_func_307327B8", "gl_func_3073263C", "gl_func_30732740", "gl_func_30732294",
    "gl_func_3073254C", "gl_func_307327C8", "gl_func_30732848", "gl_func_30732AB4", "gl_func_30732C94", "gl_func_30732D98",
    "gl_func_308BBF88", "gl_func_3074E5B8", "gl_func_3074E67C", "gl_func_3074E758",
    // Cameras and input managers that call the engine.
    "gl_func_30871438", "gl_func_30874FD0", "gl_func_3087500C", "gl_func_30877144", "gl_func_30877364", "gl_func_30877908",
    "gl_func_30878130", "gl_func_30876854", "gl_func_30876A98", "gl_func_308764A8", "gl_func_30876C5C", "gl_func_30877C00",
    "gl_func_30878394", "gl_func_30878D90", "gl_func_308793D8", "gl_func_3089A144", "gl_func_3089A1BC", "gl_func_3089EB58",
    "gl_func_3089F674", "gl_func_308FC568", "gl_func_3087DE98", "gl_func_3087E378", "gl_func_3087D2C0", "gl_func_3087DC5C",
    "gl_func_3087E1D0", "gl_func_3088C6EC", "gl_func_30754320", "gl_func_30754CAC", "gl_func_30753154", "gl_func_30844414",
    "gl_func_30753A00", "gl_func_30844890",
    // The arithmetic they use, its imports, and an unused copy of a part.
    "gl_func_30776248", "gl_func_30777638", "gl_func_30789098", "gl_func_30787904", "gl_func_30788624", "gl_func_30788174",
    "gl_func_3078887C", "gl_func_309FF48C", "gl_func_309FF4CC", "gl_func_309FF3EC", "gl_func_309FF3CC", "gl_func_3087D8E8",
    // Fights: damage, statistics, the Scorpion, combos, and states. First what calls nothing.
    "gl_func_3050E1B4", "gl_func_304DAD04", "gl_func_307CD558", "gl_func_304DAD34", "gl_func_307CCF04", "gl_func_307CCEC8",
    "gl_func_3084CAF8", "gl_func_3084CAD4", "gl_func_3084CD18", "gl_func_3084DAC8", "gl_func_3084D350", "gl_func_30787458",
    "gl_func_30787450", "gl_func_307874E0",
    // What calls the engine.
    "gl_func_307CF3C8", "gl_func_307CD3F0", "gl_func_304E8268", "gl_func_304DAEE4", "gl_func_304679A0", "gl_func_304678B4",
    "gl_func_30466F08", "gl_func_30466F74", "gl_func_30466FDC", "gl_func_30467044", "gl_func_30467294", "gl_func_30463DB0",
    "gl_func_30464284", "gl_func_304651E8", "gl_func_3046455C", "gl_func_3084CB28", "gl_func_3084DDCC", "gl_func_3084D370",
    "gl_func_306B20C0", "gl_func_3018C620", "gl_func_30244F50", "gl_func_30244B70", "gl_func_3024ADD4", "gl_func_309569F0",
    "gl_func_30207618", "gl_func_304F8364", "gl_func_307873F4", "gl_func_307872C4",
];

fn main() {
    println!("cargo::rustc-check-cfg=cfg(have_recompiled)");
    println!("cargo::rustc-check-cfg=cfg(have_gamelogic_image)");
    println!("cargo::rustc-check-cfg=cfg(have_eboot_image)");
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=src/harness.cpp");
    println!("cargo::rerun-if-changed=../include");
    println!("cargo::rerun-if-changed=../../port/cheats.mm");

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let recomp = directory("RECOMP_DIR", root.join("port/recompiled"));
    let toolkit = directory("PS3RECOMP_DIR", root.join("third_party/ps3recomp"));
    let gamelogic = directory("GAMELOGIC_RECOMP_DIR", root.join("port/recompiled_gamelogic2"));
    for directory in [&recomp, &gamelogic] {
        println!("cargo::rerun-if-changed={}", directory.display());
        if !directory.join("ppu_recomp.h").exists() {
            println!("cargo::warning=no recompiled code in {}: differential tests are ignored", directory.display());
            return;
        }
    }

    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let mut text = String::new();
    originals(&recomp, &EBOOT, &mut text);
    originals(&gamelogic, &GAMELOGIC, &mut text);
    fs::write(out.join("originals.inc"), text).unwrap();
    fs::write(out.join("costume_filter.inc"), costume_filter(&gamelogic)).unwrap();
    let cheats = fs::read_to_string(root.join("port/cheats.mm")).unwrap();
    fs::write(out.join("health_hook.inc"), health_hook(&cheats)).unwrap();
    fs::write(out.join("cheat_service.inc"), cheat_service(&cheats)).unwrap();

    fs::write(out.join("cheat_service_needs.inc"), CHEAT_SERVICE_NEEDS).unwrap();

    let object = out.join("harness.o");
    run(Command::new(env::var("CXX").unwrap_or("c++".into()))
        .args(["-std=c++20", "-O1", "-fwrapv", "-ffp-contract=off", "-w", "-c"])
        .args(["-fno-threadsafe-statics", "src/harness.cpp"])
        .arg("-I").arg(&out)
        .arg("-I").arg(&recomp)
        .arg("-I").arg(toolkit.join("runtime/ppu"))
        .arg("-I").arg("../include")
        .arg("-o").arg(&object));
    let library = out.join("libharness.a");
    let _ = fs::remove_file(&library);
    run(Command::new(env::var("AR").unwrap_or("ar".into())).arg("crs").arg(&library).arg(&object));

    println!("cargo::rustc-link-search=native={}", out.display());
    println!("cargo::rustc-link-lib=static=harness");
    println!("cargo::rustc-cfg=have_recompiled");

    let image = directory("GAMELOGIC_IMAGE", root.join("analysis/gl/GameLogic_image.bin"));
    println!("cargo::rerun-if-changed={}", image.display());
    if image.exists() {
        println!("cargo::rustc-env=GAMELOGIC_IMAGE={}", image.canonicalize().unwrap().display());
        println!("cargo::rustc-cfg=have_gamelogic_image");
    } else {
        println!("cargo::warning=no {}: the tests of the challenges, streaming and cameras are ignored", image.display());
    }
    let eboot = directory("EBOOT_IMAGE", root.join("game_code/EBOOT.elf"));
    println!("cargo::rerun-if-changed={}", eboot.display());
    if eboot.exists() {
        println!("cargo::rustc-env=EBOOT_IMAGE={}", eboot.canonicalize().unwrap().display());
        println!("cargo::rustc-cfg=have_eboot_image");
    } else {
        println!("cargo::warning=no {}: the tests of the audio, and of cameras that use the engine, are ignored", eboot.display());
    }
}

/// What cheats.mm has between those parts, as far as they need it. No clock here.
const CHEAT_SERVICE_NEEDS: &str = "
static uint32_t rd(uint32_t a) { return vm_read32(a); }
static Fn real_send[2], real_set;
static std::atomic<double> asked{1.0};
static double factor() { return 1.0; }
";

fn directory(variable: &str, default: PathBuf) -> PathBuf {
    println!("cargo::rerun-if-env-changed={variable}");
    env::var_os(variable).map_or(default, PathBuf::from)
}

fn run(command: &mut Command) {
    let status = command.status().unwrap_or_else(|e| panic!("{command:?}: {e}"));
    assert!(status.success(), "{command:?} failed");
}

/// God Mode, exactly as the port has it: the wrapper around the health manager's
/// message handler. The rest of its file needs AppKit and the whole game.
fn health_hook(cheats: &str) -> &str {
    between(cheats, "\nvoid health_hook(ppu_context* ctx)\n{", "\n}\n")
}

/// The part of `text` from `start` to the first `end` after it, with both.
fn between<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
    let text = &text[text.find(start).unwrap_or_else(|| panic!("no {start:?}"))..];
    &text[..start.len() + text[start.len()..].find(end).unwrap_or_else(|| panic!("no {end:?} after {start:?}")) + end.len()]
}

/// The cheats that change challenges, upgrades, costumes and essence, exactly as
/// the port has them: their constants and flags, and all that `service` needs.
fn cheat_service(cheats: &str) -> String {
    let service = &cheats[cheats.find("\nppu_context below(").expect("cheats.mm has below")..];
    let end = service.find("\nvoid service(ppu_context* ctx)\n{").expect("cheats.mm has service after it");
    format!(
        "{}\n#include \"cheat_service_needs.inc\"\n{}{}",
        between(cheats, "/* GameLogic (BLUS30499) */", "\nint trace = 0;"),
        &service[..end],
        between(service, "\nvoid service(ppu_context* ctx)\n{", "\n}\n"),
    )
}

/// The costume menu's test for costumes that came as a download, cut out of the
/// function that builds the menu: r3 = whether costume r25 of list r7 is left out.
fn costume_filter(recomp: &Path) -> String {
    let mut menu = String::from("\nvoid func_\n"); // no helpers at the top
    originals(recomp, &["gl_func_30426B24"], &mut menu);
    let filter = between(&menu, "\nloc_30426D28:\n", "\nloc_30426D7C:\n");
    let filter = &filter["\nloc_30426D28:\n".len()..filter.len() - "\nloc_30426D7C:\n".len()];
    let filter = filter.replace("goto loc_30426D7C;", "{ ctx->gpr[3] = 0; return; }").replace("goto loc_30426D14;", "{ ctx->gpr[3] = 1; return; }");
    assert!(!filter.contains("goto") && !filter.contains("_call("), "the filter is not where it was");
    format!("static void costume_filter(ppu_context* ctx)\n{{\n    PPU_MM_SNAP\n{filter}\n    ctx->gpr[3] = 0;\n}}\n")
}

/// Appends the helpers at the top of a recompiled file (once), then each of
/// `functions`, renamed to `recomp_<function>`.
fn originals(recomp: &Path, functions: &[&str], result: &mut String) {
    let mut files: Vec<_> = fs::read_dir(recomp).unwrap().map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "cpp")).collect();
    files.sort();
    let mut found = 0;
    for file in files {
        let text = fs::read_to_string(&file).unwrap();
        // Once through each file: together they are large.
        for (at, start) in text.match_indices("\nvoid ") {
            let Some((function, body)) = text[at + start.len()..].split_once("(ppu_context* ctx) {") else { break };
            if !functions.contains(&function) {
                continue;
            }
            if result.is_empty() {
                *result += &text[..text.find("\nvoid func_").expect("the file has functions")];
            }
            let end = body.find("\n}\n").expect("the function has an end") + 3;
            *result += &format!("\nextern \"C\" void recomp_{function}(ppu_context* ctx) {{{}", &body[..end]);
            found += 1;
        }
    }
    assert_eq!(found, functions.len(), "not every function under test is in {}", recomp.display());
}
