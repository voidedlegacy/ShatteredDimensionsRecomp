#!/usr/bin/env python3
"""Writes a stand-in for the recompiled game, so that the whole program can be
built, linked and started where there is no game.

    port/make_stub_game.py PS3RECOMP_DIR OUTPUT_DIR

OUTPUT_DIR gets what generate_game.py makes of a disc, for the same CMake
variables. Every function the port names is there and does nothing. The entry
point is the toolkit's smoke title (runtime/ppu/tests/smoke): written by hand, it
starts a thread, draws three frames and prints "[smoke] PASS".

OUTPUT_DIR/installed holds what lies beside the program, and OUTPUT_DIR/disc a
PS3_GAME folder that passes for the player's. Nothing comes from the game."""
import re
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
MIXER = "spu_defb80bcad27fe066d89b1581b10fe3a4f31b4fb4ea3e2f46469657ede7272c1"


def named_functions():
    """All recompiled functions that the port and its Rust code call or replace."""
    root = HERE.parent
    files = [HERE / "CMakeLists.txt", *HERE.glob("*.cpp"), *HERE.glob("*.h"), *(root / "rust/include").glob("*.h*")]
    text = "\n".join(p.read_text(encoding="utf-8") for p in files)
    names = set(re.findall(r"\b(?:recomp_)?((?:gl_)?func_[0-9A-F]{8})\b", text))
    return (sorted(n for n in names if not n.startswith("gl_")), sorted(n for n in names if n.startswith("gl_")))


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8", newline="\n")


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    kit, out = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
    game, logic = named_functions()
    recompiled, installed = out / "recompiled", out / "installed"
    recompiled.mkdir(parents=True, exist_ok=True)
    installed.mkdir(parents=True, exist_ok=True)
    header = recompiled / "ppu_recomp.h"
    subprocess.run([sys.executable, kit / "tools/make_smoke_elf.py", "--out", installed / "EBOOT.elf", "--header", header], check=True)

    preamble = header.read_text(encoding="utf-8")
    # C++ functions, as in the lifter's output. The smoke title itself is C.
    declare = lambda names: "\n#ifdef __cplusplus\n" + "".join(f"void {n}(ppu_context* ctx);\n" for n in names) + "#endif\n"
    define = lambda names: "".join(f"\nvoid {n}(ppu_context* ctx) {{ (void)ctx; }}\n" for n in names)
    first = '#include "ppu_recomp.h"\n'
    own = set(re.findall(r"\bfunc_[0-9A-F]{8}\b", preamble))
    game = [n for n in game if n not in own]
    write(header, preamble + declare(game))
    write(recompiled / "stub_functions.cpp", first + define(game))
    write(recompiled / "smoke_recomp.c", (kit / "runtime/ppu/tests/smoke/smoke_recomp.c").read_text(encoding="utf-8"))

    logic_dir = out / "recompiled_gamelogic2"
    write(logic_dir / "ppu_recomp.h", re.sub(r"\bfunction_table", "gl_function_table", preamble) + declare(logic))
    rows = "".join(f"    {{ 0x{n[-8:]}ULL, {n} }},\n" for n in logic)
    write(logic_dir / "stub_functions.cpp", first + define(logic) +
          f"\nconst func_entry gl_function_table[] = {{\n{rows}    {{ 0, 0 }}\n}};\n"
          f"const uint64_t gl_function_table_count = {len(logic)};\n")

    write(out / "gamelogic_links.inc", "{0u, 0x30000000u, 0u},\n")
    write(out / "dsp_signature.inc", ", ".join(["0"] * 16) + "\n")
    write(out / "fmod_dsp/spu_recomp.c", "void fmod_dsp_spu_recomp_register(void) {}\n")
    write(out / f"spu/{MIXER}/spu_recomp.c",
          f'#include "spu_context.h"\nvoid {MIXER}_spu_func_00003050(spu_context* c) {{ (void)c; }}\n'
          f"void {MIXER}_spu_recomp_register(void) {{}}\n")
    (installed / "GameLogic.bin").write_bytes(bytes(256))
    (out / "disc/PS3_GAME/USRDIR/Data").mkdir(parents=True, exist_ok=True)
    (out / "disc/PS3_GAME/PARAM.SFO").write_bytes(b"\0PSF, a stand-in for tests: BLUS30499\0")
    print(f"{len(game)} + {len(logic)} functions in {out}")


if __name__ == "__main__":
    main()
