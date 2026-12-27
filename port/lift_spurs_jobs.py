"""Lift raw SPURS job binaries (loaded at LS 0, entered at 0) and register them
by fingerprint. usage: lift_spurs_jobs.py TOOLKIT DUMPS_DIR OUT_DIR"""
import glob, os, re, struct, subprocess, sys
from pathlib import Path
kit, src, out = sys.argv[1:4]
os.makedirs(out, exist_ok=True)
rows = []
for n, path in enumerate(sorted(glob.glob(src + '/spujob_*.bin'))):
    fp = re.search(r'spujob_([0-9A-F]{16})_', path).group(1)
    code = open(path, 'rb').read()
    pre = f'job_{fp}_'; d = f'{out}/job_{fp}'; os.makedirs(d, exist_ok=True)
    eh = b'\x7fELF\x01\x02\x01' + bytes(9) + struct.pack('>HHIIIIIHHHHHH', 2, 23, 1, 0, 52, 0, 0, 52, 32, 1, 0, 0, 0)
    ph = struct.pack('>IIIIIIII', 1, 0x80, 0, 0, len(code), len(code), 5, 0x80)
    open(f'{d}/image.elf', 'wb').write((eh + ph).ljust(0x80, b'\0') + code)
    r = subprocess.run([sys.executable, f'{kit}/tools/spu_lifter.py', '--auto-functions', f'{d}/image.elf',
                        '--symbol-prefix', pre, '-o', d], capture_output=True, text=True)
    if r.returncode:
        sys.exit(f'SPU job {fp} failed to lift:\n{r.stdout}{r.stderr}')
    for filename in ('spu_recomp.h', 'spu_recomp.c'):
        target = Path(d) / filename
        target.write_text(target.read_text().replace('../../runtime/spu/', ''))
    c = (Path(d) / 'spu_recomp.c').read_text()
    if f'{pre}spu_func_00000000' not in c:
        sys.exit(f'SPU job {fp} has no entry point')
    print(fp, len(code), 'rc', r.returncode, 'unsupported', c.count('spu_unsupported('), 'has entry', f'{pre}spu_func_00000000' in c)
    rows.append((fp, pre, 300 + n))
with open(f'{out}/spurs_jobs_register.c', 'w') as f:
    f.write('#include "spu_workload.h"\nextern void spu_begin_image(int);\n')
    for fp, pre, i in rows:
        f.write(f'extern void {pre}spu_func_00000000(spu_context*);\nextern void {pre}spu_recomp_register(void);\n')
    f.write('__attribute__((constructor)) static void register_jobs(void)\n{\n')
    for fp, pre, i in rows:
        f.write(f'    spu_begin_image({i}); {pre}spu_recomp_register();\n    spu_workload_register_img(0x{fp}ULL, {pre}spu_func_00000000, {i}, "job {fp}");\n')
    f.write('    spu_begin_image(0);\n}\n')
