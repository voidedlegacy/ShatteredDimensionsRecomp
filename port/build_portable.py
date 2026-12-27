#!/usr/bin/env python3
"""Builds the game for Linux or Windows (x64) on that system.

    port/build_portable.py EBOOT.elf GameLogic.prx PS3_GAME [options]
    port/build_portable.py --stand-in [options]

The three files are the same as for build_macos.sh. The result is a folder,
dist/ShatteredDimensions, with the program and what has to lie beside it. It has
code made from your copy of the game: it is for you, not to be passed on.

--stand-in builds the whole program around an empty game (make_stub_game.py), to
find out without a disc whether it builds and starts here.

Needed: Clang, CMake 3.20, Ninja, Python 3.10, Rust 1.85, SDL2, glslang and the
Vulkan headers. README.md says how to get them."""
import argparse
import hashlib
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PIN = "e85647a33ce5f9391788f0e3f52ab395a7fe6a89"
UPSTREAM = "https://github.com/sp00nznet/ps3recomp"
PATCHES = [ROOT / "patches/ps3recomp.patch", ROOT / "patches/ps3recomp-vulkan.patch"]
WINDOWS = os.name == "nt"
HASHES = {
    "EBOOT.elf": "ea4c5313321757d5bd25bead8b09b9e5efe20e1ef8e4678a2faf64243885537e",
    "GameLogic.prx": "b8c44bd0433e59e0225276c06dbaa03e20e0cc046a29ffe3578427fdb43f9f26",
    "PARAM.SFO": "76bb0456d4a3b65fe82522988b176bcb5e27bd1ae5e5f7061328ecca23215807",
}


def die(text):
    sys.exit(f"Build failed: {text}")


def run(*command, **options):
    command = [str(c) for c in command]
    try:
        return subprocess.run(command, check=True, **options)
    except FileNotFoundError:
        die(f"{command[0]} is missing. See README.md.")
    except subprocess.CalledProcessError as error:
        die(f"{Path(command[0]).name} ended with {error.returncode}: {' '.join(command[:6])} ...")


def digest(*paths):
    total = hashlib.sha256()
    for path in paths:
        with open(path, "rb") as f:
            while part := f.read(1 << 20):
                total.update(part)
    return total.hexdigest()


def check(path, name):
    if not path.is_file():
        die(f"{path} is missing.")
    if digest(path) != HASHES[name]:
        die(f"{path} is not the {name} of the supported release, BLUS30499 (USA, En/Fr).")


def toolkit(work, given):
    """The pinned toolkit with both patches. A patched one is kept and used again."""
    if given:
        kit = given.resolve()
        if "RSX_VULKAN_HOST_WINDOW" not in (kit / "libs/video/rsx_vulkan_backend.h").read_text(encoding="utf-8"):
            die(f"{kit} does not have {PATCHES[1].name}.")
        return kit
    kit = work / f"ps3recomp-{digest(*PATCHES)[:16]}"
    if not kit.is_dir():
        with tempfile.TemporaryDirectory(dir=work, ignore_cleanup_errors=True) as temp:
            clone = Path(temp) / "kit"
            run("git", "init", "-q", clone)
            run("git", "-C", clone, "config", "core.autocrlf", "false")
            run("git", "-C", clone, "fetch", "-q", "--depth=1", UPSTREAM, PIN)
            run("git", "-C", clone, "checkout", "-q", "--detach", "FETCH_HEAD")
            for patch in PATCHES:
                run("git", "-C", clone, "apply", "--whitespace=nowarn", patch)
            clone.rename(kit)
    return kit


def generate(work, kit, eboot, prx, jobs):
    """The recompiled game. Takes the longest, so it is kept as well."""
    sources = [PATCHES[0], ROOT / "port/generate_game.py", ROOT / "port/lift_spurs_jobs.py", ROOT / "docs/wave3_spurs_jobs.md"]
    out = work / f"game-{digest(*sources)[:16]}"
    if not out.is_dir():
        with tempfile.TemporaryDirectory(dir=work, ignore_cleanup_errors=True) as temp:
            inputs = Path(temp)
            shutil.copy(eboot, inputs / "EBOOT.elf")
            shutil.copy(prx, inputs / "GameLogic.prx")
            run(sys.executable, "-u", ROOT / "port/generate_game.py", kit, inputs / "output",
                inputs / "EBOOT.elf", inputs / "GameLogic.prx", "--jobs", jobs,
                env={**os.environ, "PYTHONUTF8": "1", "PYTHONDONTWRITEBYTECODE": "1"})
            (inputs / "output").rename(out)
    return out


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("files", nargs="*", type=Path, metavar="FILE", help="EBOOT.elf GameLogic.prx PS3_GAME")
    parser.add_argument("--stand-in", action="store_true", help="an empty game instead of yours")
    parser.add_argument("--toolkit", type=Path, help="a ps3recomp with both patches, instead of a download")
    parser.add_argument("--vcpkg", type=Path, help="the vcpkg folder that has SDL2, glslang and the Vulkan headers")
    parser.add_argument("--work", type=Path, default=ROOT / ".build", help="for everything in between (default: .build)")
    parser.add_argument("--dist", type=Path, default=ROOT / "dist", help="where the result goes (default: dist)")
    parser.add_argument("--jobs", type=int, default=max(1, (os.cpu_count() or 2) // 2))
    parser.add_argument("--cmake", action="append", default=[], metavar="-DNAME=VALUE", help="passed on to CMake, as --cmake=-DNAME=VALUE")
    options = parser.parse_args()
    if sys.platform == "darwin":
        die("on a Mac use port/build_macos.sh.")
    if len(options.files) != (0 if options.stand_in else 3):
        parser.error("needed: EBOOT.elf GameLogic.prx PS3_GAME, or --stand-in alone")
    if not options.stand_in:
        eboot, prx, disc = (p.resolve() for p in options.files)
        check(eboot, "EBOOT.elf")
        check(prx, "GameLogic.prx")
        check(disc / "PARAM.SFO", "PARAM.SFO")
        if not (disc / "USRDIR/Data").is_dir():
            die(f"{disc} has no USRDIR/Data.")
    for tool in ("git", "cmake", "ninja", "cargo", "clang-cl" if WINDOWS else "clang"):
        if not shutil.which(tool):
            die(f"{tool} is missing. See README.md.")

    work = options.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    print("1/4 The toolkit.", flush=True)
    kit = toolkit(work, options.toolkit)
    print("2/4 The recompiled game.", flush=True)
    if options.stand_in:
        game = work / "stand-in"
        run(sys.executable, ROOT / "port/make_stub_game.py", kit, game)
        images = [game / "installed/EBOOT.elf", game / "installed/GameLogic.bin"]
    else:
        game = generate(work, kit, eboot, prx, options.jobs)
        images = [eboot, game / "metadata/GameLogic_image.bin"]

    print("3/4 Compiling.", flush=True)
    build = work / ("native-stand-in" if options.stand_in else "native")
    compilers = ("clang-cl", "clang-cl") if WINDOWS else ("clang", "clang++")
    settings = [f"-DCMAKE_C_COMPILER={compilers[0]}", f"-DCMAKE_CXX_COMPILER={compilers[1]}",
                f"-DPS3RECOMP_DIR={kit.as_posix()}", f"-DRECOMP_DIR={(game / 'recompiled').as_posix()}",
                f"-DPORT_GENERATED_DIR={game.as_posix()}", f"-DSPU_DIR={(game / 'spu').as_posix()}"]
    if options.vcpkg:
        settings.append(f"-DCMAKE_TOOLCHAIN_FILE={(options.vcpkg.resolve() / 'scripts/buildsystems/vcpkg.cmake').as_posix()}")
    configured = run("cmake", "-S", ROOT / "port", "-B", build, "-G", "Ninja", *settings, *options.cmake,
                     stdout=subprocess.PIPE, text=True, encoding="utf-8", errors="replace").stdout
    print(configured, end="")
    if not re.search(r"Vulkan: +guest programs available", configured):
        if not options.stand_in:
            die("glslang was not found. Without it the picture would have none of the game's shaders.")
        print("No glslang: enough for the stand-in, not for the game.")
    if WINDOWS and shutil.which("lld-link"):
        # In Git Bash / MSYS2, /usr/bin/link can shadow MSVC's link.exe when cargo links build scripts.
        os.environ.setdefault("CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER", "lld-link")
    run("cmake", "--build", build, "--parallel", options.jobs, "--target", "ShatteredPort")

    print("4/4 Putting it together.", flush=True)
    dist = options.dist.resolve() / ("ShatteredDimensions-stand-in" if options.stand_in else "ShatteredDimensions")
    dist.mkdir(parents=True, exist_ok=True)
    suffix = ".exe" if WINDOWS else ""
    shutil.copy2(build / f"ShatteredPort{suffix}", dist / f"ShatteredDimensions{suffix}")
    for image, name in zip(images, ("EBOOT.elf", "GameLogic.bin")):
        shutil.copyfile(image, dist / name)
    libraries = list(build.glob("*.dll"))               # vcpkg puts them beside the program
    if WINDOWS and not libraries:
        cache = (build / "CMakeCache.txt").read_text(encoding="utf-8", errors="replace")
        if found := re.search(r"^SDL2_DIR:\w+=(.+)$", cache, re.M):
            libraries = [p for p in (Path(found[1]).parent / "lib/x64/SDL2.dll", Path(found[1]).parent.parent / "bin/SDL2.dll") if p.is_file()][:1]
        if not libraries:
            print("SDL2.dll was not found. Copy it beside the program.")
    for library in libraries:
        shutil.copy2(library, dist / library.name)
    print(f"Done: {dist / f'ShatteredDimensions{suffix}'}")
    if not options.stand_in:
        print(f"First start:  ShatteredDimensions{suffix} --game-dir \"{disc}\"")


if __name__ == "__main__":
    main()
