#!/bin/bash
# Build the macOS app from the supported disc and decrypted executables.
set -Eeuo pipefail

usage() {
    echo 'Usage: port/build_macos.sh /path/to/EBOOT.elf /path/to/GameLogic.prx /path/to/PS3_GAME'
}
if [[ ${1:-} == --help && $# == 1 ]]; then
    usage
    exit 0
fi
[[ $# == 3 ]] || { usage >&2; exit 2; }

die() { echo "Build failed: $*" >&2; exit 1; }
stage=preflight
trap 'echo "Build failed during $stage (line $LINENO)." >&2' ERR

root="$(cd "$(dirname "$0")/.." && pwd -P)"
work="$root/.build"
pin=e85647a33ce5f9391788f0e3f52ab395a7fe6a89
jobs=${BUILD_JOBS:-2}
[[ "$jobs" =~ ^[1-9][0-9]*$ ]] || die 'BUILD_JOBS must be a positive integer.'
[[ "$(uname -s)" == Darwin && "$(uname -m)" == arm64 ]] || die 'Use a native Apple Silicon shell.'
os_version="$(sw_vers -productVersion)"
(( ${os_version%%.*} >= 14 )) || die 'macOS 14 or later is required.'
for tool in git python3 cmake ninja cargo rustc brew codesign plutil otool install_name_tool sips iconutil; do
    command -v "$tool" >/dev/null || die "Missing $tool. See Building (macOS) in README.md."
done
xcrun --find clang >/dev/null || die 'Install or select Xcode command line tools.'
xcrun --sdk macosx --show-sdk-path >/dev/null || die 'Select an Xcode installation with the macOS SDK.'
sdk_version="$(xcrun --sdk macosx --show-sdk-version)"
(( ${sdk_version%%.*} >= 14 )) || die "Select a macOS 14 or newer SDK. Found $sdk_version."
if (( ${sdk_version%%.*} < 26 )); then echo "SDK $sdk_version: building without Smooth Motion."; fi
python3 - "$(cmake --version)" "$(rustc --version)" <<'PY'
import re
import sys

for name, actual, minimum in (
    ("Python", sys.version, (3, 10)),
    ("CMake", sys.argv[1], (3, 20)),
    ("Rust", sys.argv[2], (1, 85)),
):
    version = tuple(map(int, re.search(r"(\d+)\.(\d+)", actual).groups()))
    if version < minimum:
        sys.exit(f"{name} {'.'.join(map(str, minimum))} or later is required. Found {actual}.")
PY
sdl2="$(brew --prefix sdl2-compat)"
sdl3="$(brew --prefix sdl3)"
[[ -f "$sdl2/lib/libSDL2-2.0.0.dylib" && -f "$sdl3/lib/libSDL3.0.dylib" ]] \
    || die 'Install SDL with brew install sdl2-compat sdl3.'

[[ -f "$1" && -f "$2" ]] || die 'Supply readable decrypted EBOOT.elf and GameLogic.prx files.'
[[ -f "$3/PARAM.SFO" && -f "$3/ICON0.PNG" && -d "$3/USRDIR/Data" ]] \
    || die 'Supply the PS3_GAME directory containing PARAM.SFO, ICON0.PNG and USRDIR/Data.'
eboot="$(cd "$(dirname "$1")" && pwd -P)/$(basename "$1")"
prx="$(cd "$(dirname "$2")" && pwd -P)/$(basename "$2")"
game="$(cd "$3" && pwd -P)"
check_hash() {
    local actual
    actual="$(shasum -a 256 < "$1")"
    actual=${actual%% *}
    [[ "$actual" == "$2" ]] || die "$3 SHA-256 mismatch. Use the supported BLUS30499 (USA, En/Fr) release. Expected $2, got $actual."
}
check_hash "$eboot" ea4c5313321757d5bd25bead8b09b9e5efe20e1ef8e4678a2faf64243885537e EBOOT.elf
check_hash "$prx" b8c44bd0433e59e0225276c06dbaa03e20e0cc046a29ffe3578427fdb43f9f26 GameLogic.prx
check_hash "$game/PARAM.SFO" 76bb0456d4a3b65fe82522988b176bcb5e27bd1ae5e5f7061328ecca23215807 PARAM.SFO

mkdir -p "$work"
lock="$work/build.lock"
mkdir "$lock" || die "Another build holds $lock. If no build is running, remove the empty lock directory."
temp=
cleanup() {
    if [[ -n "$temp" ]]; then rm -rf "$temp"; fi
    rm -f "$lock/index" "$lock/index.lock"
    rmdir "$lock"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
export PYTHONDONTWRITEBYTECODE=1

stage='toolkit checkout'
echo '1/4 Preparing the pinned ps3recomp toolkit.'
patch="$root/patches/ps3recomp.patch"
patch_hash="$(shasum -a 256 < "$patch" | awk '{print $1}')"
kit="$work/ps3recomp-$pin-$patch_hash"
if [[ ! -d "$kit" ]]; then
    temp="$(mktemp -d "$work/toolkit.XXXXXXXX")"
    git init -q "$temp"
    git -C "$temp" fetch --depth=1 https://github.com/sp00nznet/ps3recomp "$pin"
    git -C "$temp" checkout -q --detach FETCH_HEAD
    git -C "$temp" apply "$patch"
    mv "$temp" "$kit"
    temp=
fi
[[ "$(git -C "$kit" rev-parse HEAD)" == "$pin" ]] || die "Unexpected toolkit checkout at $kit."
# Compare against a fresh patched index, including tools outside patch hunks.
(
    export GIT_INDEX_FILE="$lock/index"
    git -C "$kit" read-tree "$pin"
    git -C "$kit" apply --cached --whitespace=nowarn "$patch"
    git -C "$kit" diff --quiet || die "Modified toolkit files in $kit"
    [[ -z "$(git -C "$kit" ls-files --others)" ]] || die "Unexpected toolkit files in $kit"
)

stage='game input generation'
echo '2/4 Generating game inputs.'
key="$(cat "$patch" "$root/port/generate_game.py" "$root/port/lift_spurs_jobs.py" \
    "$root/docs/wave3_spurs_jobs.md" "$0" | shasum -a 256 | awk '{print $1}')"
generated="$work/generated-$key"
manifest() {
    python3 - "$1" <<'PYTHON'
import hashlib
import sys
from pathlib import Path

root = Path(sys.argv[1])
for path in sorted(root.rglob("*")):
    if path.is_symlink():
        sys.exit(f"Unexpected generated link: {path}")
    if path.is_file():
        print(hashlib.sha256(path.read_bytes()).hexdigest(), path.relative_to(root))
PYTHON
}
if [[ -d "$generated" ]]; then
    manifest "$generated" | cmp -s - "$generated.sha256" || die "Incomplete or modified generation at $generated. Move it aside and rerun."
else
    temp="$(mktemp -d "$work/generation.XXXXXXXX")"
    ln -s "$eboot" "$temp/EBOOT.elf"
    ln -s "$prx" "$temp/GameLogic.prx"
    python3 -u "$root/port/generate_game.py" "$kit" "$temp/output" \
        "$temp/EBOOT.elf" "$temp/GameLogic.prx" --jobs "$jobs"
    manifest "$temp/output" > "$temp/manifest"
    mv "$temp/manifest" "$generated.sha256"
    mv "$temp/output" "$generated"
    rm -rf "$temp"
    temp=
fi

stage=compilation
echo '3/4 Compiling the macOS executable.'
cmake -S "$root/port" -B "$work/native" -G Ninja \
    -DCMAKE_OSX_ARCHITECTURES=arm64 -DCMAKE_OSX_DEPLOYMENT_TARGET=14.0 \
    -DCMAKE_EXE_LINKER_FLAGS=-Wl,-headerpad_max_install_names \
    -DPS3RECOMP_DIR="$kit" -DRECOMP_DIR="$generated/recompiled" \
    -DPORT_GENERATED_DIR="$generated" -DSPU_DIR="$generated/spu" \
    -DCMAKE_PREFIX_PATH="$sdl2"
cmake --build "$work/native" --parallel "$jobs" --target ShatteredPort

stage=packaging
echo '4/4 Packaging and verifying the app.'
"$root/port/make_app.sh" "$root/dist" "$work/native/ShatteredPort" "$eboot" \
    "$generated/metadata/GameLogic_image.bin" "$game" "$sdl3/lib/libSDL3.0.dylib"
echo "$root/dist/Shattered Dimensions.app"
