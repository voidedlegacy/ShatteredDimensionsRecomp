"""Generate build inputs from the supported decrypted executables."""
import argparse
import hashlib
import json
import re
import struct
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
GL_BASE = 0x30000000


def run(script, *args):
    subprocess.run([sys.executable, str(script), *map(str, args)], check=True)


def read_json(path):
    return json.loads(path.read_text())


def clip_functions(src, dst, code_end, extra=()):
    functions = read_json(src)
    functions[-1]["end"] = hex(extra[0] if extra else code_end)
    functions.extend({"start": hex(start), "end": hex(start + 32)} for start in extra)
    dst.write_text(json.dumps(functions))


def prepare_ppu(tools, out, eboot, prx, jobs, metadata_only):
    sys.path.insert(0, str(tools))
    from ppu_loader import ELFFile, _cstr, read_vaddr
    from lift_prx import Prx

    meta = out / "metadata"
    run(tools / "ppu_loader.py", eboot, "-o", meta)
    run(tools / "lift_prx.py", prx, "--base", hex(GL_BASE), "-o", meta)
    elf = ELFFile(str(eboot))
    elf.load()
    eboot_end = max(s.sh_addr + s.sh_size for s in elf.section_headers if s.sh_flags & 4)
    clip_functions(meta / "EBOOT.functions.json", meta / "EBOOT.clip.json", eboot_end)

    gl_elf = ELFFile(str(prx))
    gl_elf.load()
    # The final executable section consists of 32-byte import trampolines.
    stubs = max((s for s in gl_elf.section_headers if s.sh_flags & 4), key=lambda s: s.sh_addr)
    gl_end = GL_BASE + stubs.sh_addr + stubs.sh_size
    clip_functions(meta / "GameLogic_functions.json", meta / "GameLogic.clip.json",
                   gl_end, range(GL_BASE + stubs.sh_addr, gl_end, 32))
    gl_meta = read_json(meta / "GameLogic_exports.json")

    def read(addr, fmt):
        return struct.unpack(">" + fmt, read_vaddr(elf, addr, struct.calcsize(">" + fmt)))

    # ET_EXEC process PRX parameters give the addresses of the export table.
    proc = next(p.p_vaddr for p in elf.program_headers if p.p_type == 0x60000002)
    start, end = read(proc + 16, "II")
    exports = {}
    while start < end:
        size, _, _, _, count = read(start, "BBHHH")
        if not size:
            start += 4
            continue
        name, nids, opds = read(start + 16, "III")
        exports[_cstr(elf, name)] = {read(nids + i * 4, "I")[0]: read(opds + i * 4, "I")[0]
                         for i in range(count)}
        start += size

    image = (meta / "GameLogic_image.bin").read_bytes()
    module = Prx(str(prx))
    start, end = struct.unpack_from(">II", module.data, module.modinfo_off + 0x2C)
    rows = []
    while start < end:
        size = image[start]
        count = struct.unpack_from(">H", image, start + 6)[0]
        name, nids, slots = struct.unpack_from(">III", image, start + 16)
        library = image[name - GL_BASE:image.index(0, name - GL_BASE)].decode("ascii")
        for index in range(count):
            nid = struct.unpack_from(">I", image, nids - GL_BASE + index * 4)[0]
            rows.append((nid, slots + index * 4, exports[library][nid]))
        start += size or 0x2C
    (out / "gamelogic_links.inc").write_text(
        "".join("{0x%08Xu, 0x%08Xu, 0x%08Xu},\n" % row for row in rows)
    )

    if not metadata_only:
        common = ["--source-name", "ppu_recomp.cpp", "--chunk-lines", "180000", "-j", jobs]
        run(tools / "ppu_lifter.py", eboot, *common, "--code-end", hex(eboot_end),
            "--functions", meta / "EBOOT.clip.json", "--hle-stubs", meta / "EBOOT.imports.json",
            "-o", out / "recompiled")
        run(tools / "ppu_lifter.py", meta / "GameLogic_image.bin", *common, "--raw",
            "--base", hex(GL_BASE), "--toc", gl_meta["toc"], "--code-end", hex(gl_end),
            "--functions", meta / "GameLogic.clip.json", "--symbol-prefix", "gl_",
            "-o", out / "recompiled_gamelogic2")


def extract_jobs(eboot, out):
    from ppu_loader import ELFFile, read_vaddr
    from build_spu_workloads import fnv1a64

    # Reuse the pinned release's existing reverse-engineering notes as the
    # catalog. Each extracted image must match the runtime's fingerprint.
    catalog = (ROOT / "docs/wave3_spurs_jobs.md").read_text()
    sizes = {fp[:8]: (fp, int(size)) for fp, size in re.findall(
        r"^\| \**([A-F0-9]{16})\** \| (\d+) \|", catalog, re.MULTILINE)}
    addresses = re.findall(r"^\| ([A-F0-9]{8}) \| (0x[0-9A-F]+) \|", catalog, re.MULTILINE)
    if len(sizes) != 19 or len(addresses) != 17:
        raise ValueError("SPURS job catalog is incomplete")
    elf = ELFFile(str(eboot))
    elf.load()
    binaries = {short: read_vaddr(elf, int(addr, 16), sizes[short][1])
                for short, addr in addresses}
    out.mkdir()
    for short, (fp, size) in sizes.items():
        # The remaining two entries in the catalog are zero-filled captures.
        image = binaries.get(short, bytes(size))
        if image is None or f"{fnv1a64(image):016X}" != fp:
            raise ValueError(f"EBOOT does not contain the expected SPURS image {fp}")
        (out / f"spujob_{fp}_{size}.bin").write_bytes(image)


def verify_workloads(report):
    expected = {502249483: "unsupported", 270734938: "registered", 425356566: "registered"}
    programs = report["programs"]
    if len(programs) != len(expected) or {p["image_id"]: p["status"] for p in programs} != expected:
        raise ValueError("Unexpected SPU workload coverage. Only the mixer can use manual registration.")


def dsp_signature(blob):
    # The supported DSP's first executable PT_LOAD starts at local address 0x80.
    ph = struct.unpack_from(">I", blob, 28)[0]
    kind, offset, addr, _, size, _, flags = struct.unpack_from(">7I", blob, ph)
    if kind != 1 or addr != 0x80 or not flags & 1 or size < 16 or offset + size > len(blob):
        raise ValueError("Invalid DSP executable segment")
    return blob[offset:offset + 16]


def prepare_spu(tools, out, eboot):
    from build_spu_workloads import debase_includes
    from extract_spu_images import find_spu_images

    dumps = out / "metadata" / "jobs"
    extract_jobs(eboot, dumps)
    run(ROOT / "port/lift_spurs_jobs.py", tools.parent, dumps, out / "spurs_jobs")

    if len(list((out / "spurs_jobs").glob("job_*/spu_recomp.c"))) != 19:
        raise ValueError("Expected 19 lifted SPURS jobs")
    data = eboot.read_bytes()
    embedded = out / "metadata" / "embedded"
    embedded.mkdir()
    images = []
    for offset, size in find_spu_images(data):
        blob = data[offset:offset + size]
        path = embedded / f"spu_{hashlib.sha256(blob).hexdigest()}.elf"
        path.write_bytes(blob)
        images.append((offset, path))
    if len(images) != 3:
        raise ValueError(f"Expected three embedded SPU ELFs, found {len(images)}")
    (_, mixer), (_, dsp), _ = sorted(images)
    signature = dsp_signature(dsp.read_bytes())
    (out / "dsp_signature.inc").write_text(", ".join(map(str, signature)) + "\n")
    spu = out / "spu"
    run(tools / "build_spu_workloads.py", "--input", eboot, "--lifted", spu,
        "--out", spu / "spu_workloads.c", "--constructor", "--allow-partial")
    verify_workloads(read_json(spu / "inventory.json"))
    # The workload tool rejects the mixer when it decodes its trailing debug
    # data. The port already registers its valid entry in audio_mixer_register.c.
    for image, prefix, dest, options in (
        (mixer, mixer.stem + "_", spu / mixer.stem, []),
        (dsp, "fmod_dsp_", out / "fmod_dsp", ["--reloc"]),
    ):
        run(tools / "spu_lifter.py", image, "--auto-functions", image,
            "--symbol-prefix", prefix, "-o", dest, *options)
        for filename in ("spu_recomp.h", "spu_recomp.c"):
            debase_includes(str(dest / filename))
        header = (dest / "spu_recomp.h").read_text()
        if prefix + "spu_recomp_register" not in header or (
                image == mixer and prefix + "spu_func_00003050" not in header):
            raise ValueError(f"Missing SPU registration or mixer entry in {dest}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("toolkit", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("eboot", type=Path)
    parser.add_argument("prx", type=Path)
    parser.add_argument("--jobs", type=int, default=2)
    parser.add_argument("--metadata-only", action="store_true")
    args = parser.parse_args()
    tools = args.toolkit / "tools"
    try:
        prepare_ppu(tools, args.output, args.eboot, args.prx, args.jobs, args.metadata_only)
        if args.metadata_only:
            extract_jobs(args.eboot, args.output / "metadata" / "jobs")
        else:
            prepare_spu(tools, args.output, args.eboot)
    except (ValueError, OSError, KeyError, struct.error, subprocess.CalledProcessError) as error:
        sys.exit(f"Game input generation failed: {error}")


if __name__ == "__main__":
    main()
