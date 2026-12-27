#!/bin/bash
# check_cross_compile.sh -- finds code that only builds on a Mac, without a game.
#
#   port/check_cross_compile.sh --ps3recomp DIR [options]
#
# Steps, each can be asked for alone with --only (several: --only cross,rust):
#   patch      patches/ps3recomp.patch applies to a clean upstream checkout
#   cross      zig compiles the patched runtime and the port's portable files for
#              Linux and Windows. Objects only: nothing is linked or started
#   rust       cargo check of every crate for macOS, Linux and Windows
#   synthetic  builds synthetic_boot for this system and runs it. Only if asked
#              for: --only synthetic, or --synthetic for all four steps
#
# Options, or the variable of the same meaning:
#   --ps3recomp DIR   PS3RECOMP_DIR       upstream with our patch. Not needed if
#                                         there is an upstream to make it from
#   --upstream DIR    PS3RECOMP_UPSTREAM  clean upstream at the commit below
#   --out DIR         OUT                 objects and logs, run/ci_harness_scratch
#   --skip-port-wip   leaves out main.cpp, frame_rate.cpp and port_modules.cpp
#   --runtime-lib F   synthetic: link the whole runtime F, not the engine's files
#   --vulkan          synthetic: with the Vulkan backend. --require-vulkan fails
#                     if no frame was drawn with it
#   --sanitize        synthetic: with the address and undefined sanitizers
#   ZIG, CC, CXX, JOBS, SDL2_INCLUDE (holds SDL2/SDL.h), SDL2_LIBS, VULKAN_INCLUDE,
#   GLSLANG_INCLUDE, GLSLANG_LIBS
#
# No game file is needed: the lifter's header is a stub made by upstream's own tool,
# and the tests that need the original code are told that there is none.
set -u
UPSTREAM_COMMIT=e85647a33ce5f9391788f0e3f52ab395a7fe6a89
here() { pwd -W 2>/dev/null || pwd; }          # Git's bash on Windows: D:/x, not /d/x
ROOT=$(cd "$(dirname "$0")/.." && here)
PS3=${PS3RECOMP_DIR:-} UP=${PS3RECOMP_UPSTREAM:-} OUT=${OUT:-$ROOT/run/ci_harness_scratch}
STEPS=patch,cross,rust SKIP_WIP=0 RUNTIME_LIB='' VULKAN='' SANITIZE=''
usage() { sed -n '2,31s/^# \{0,1\}//p' "$0"; exit "$1"; }
while [ $# -gt 0 ]; do
  case $1 in
    --ps3recomp|--upstream|--out|--only|--runtime-lib)
      [ $# -ge 2 ] || usage 2
      case $1 in --ps3recomp) PS3=$2;; --upstream) UP=$2;; --out) OUT=$2;; --only) STEPS=$2;; --runtime-lib) RUNTIME_LIB=$2;; esac
      shift;;
    --synthetic) STEPS=$STEPS,synthetic;;
    --skip-port-wip) SKIP_WIP=1;;
    --vulkan|--require-vulkan) VULKAN=$1;;
    --sanitize) SANITIZE='-fsanitize=address,undefined -fno-sanitize-recover=undefined';;
    -h|--help) usage 0;;
    *) echo "unknown option $1" >&2; usage 2;;
  esac
  shift
done
wants() { case ",$STEPS," in *",$1,"*) return 0;; esac; return 1; }
for step in $(echo "$STEPS" | tr , ' '); do
  case $step in patch|cross|rust|synthetic) ;; *) echo "unknown step $step" >&2; exit 2;; esac
done
mkdir -p "$OUT" && OUT=$(cd "$OUT" && here) || exit 1
[ -z "$RUNTIME_LIB" ] || RUNTIME_LIB=$(cd "$(dirname "$RUNTIME_LIB")" && here)/$(basename "$RUNTIME_LIB")
JOBS=${JOBS:-$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 4)}
# On somebody's own Mac this stays out of the way.
LOW=''; if [ -z "${CI:-}" ] && command -v taskpolicy >/dev/null; then LOW='taskpolicy -b'; fi
FAILED=0
pass() { echo "ok    $*"; }
fail() { echo "FAIL  $*"; FAILED=1; }

# ---- patch --------------------------------------------------------------------
if [ -n "$UP" ]; then
  UP=$(cd "$UP" && here) || exit 1
  if [ "$(git -C "$UP" rev-parse HEAD)" != $UPSTREAM_COMMIT ]; then
    fail "patch: $UP is not at $UPSTREAM_COMMIT"
  elif [ -n "$(git -C "$UP" status --porcelain --untracked-files=no)" ]; then
    fail "patch: $UP has local changes, the check needs a clean checkout"
  elif git -C "$UP" apply --check "$ROOT/patches/ps3recomp.patch"; then
    ! wants patch || pass "patch: applies to $UPSTREAM_COMMIT"
    if [ -z "$PS3" ]; then
      PS3=$OUT/ps3recomp                    # made new each time, from the commit
      rm -rf "$PS3" && git clone -q --no-checkout "$UP" "$PS3" && git -C "$PS3" checkout -q $UPSTREAM_COMMIT &&
        git -C "$PS3" apply "$ROOT/patches/ps3recomp.patch" || { fail "patch: no patched copy in $PS3"; exit 1; }
    fi
  else
    fail "patch: does not apply to $UPSTREAM_COMMIT"
  fi
elif wants patch; then
  echo "--    patch: not checked, no --upstream"
fi
if wants cross || wants synthetic; then
  [ -n "$PS3" ] && [ -f "$PS3/libs/video/rsx_draw_engine.h" ] || { echo "no patched ps3recomp: pass --ps3recomp or --upstream" >&2; exit 2; }
  PS3=$(cd "$PS3" && here)
fi

# The folder that holds SDL2/SDL.h.
find_sdl2() {
  local d
  for d in "${SDL2_INCLUDE:-}" "$(brew --prefix sdl2 2>/dev/null)/include" "$(sdl2-config --prefix 2>/dev/null)/include" /usr/include; do
    [ -f "$d/SDL2/SDL.h" ] && { echo "$d"; return; }
  done
}
find_vulkan() {
  local d
  for d in "${VULKAN_INCLUDE:-}" "$(brew --prefix vulkan-headers 2>/dev/null)/include" "${VULKAN_SDK:-/nowhere}/Include" /usr/include; do
    [ -f "$d/vulkan/vulkan.h" ] && { echo "$d"; return; }
  done
}
LIBS="system filesystem input audio video network spurs sync codec font misc hardware"

# ---- cross --------------------------------------------------------------------
cross_one() {   # target, file
  local target=$1 file=$2 name flags c
  name=$(echo "${file#"$PS3"/}" | sed "s|^$ROOT/||; s|[/ ]|_|g")
  flags="$FLAGS_ALL"
  case $target in *windows*) flags="$flags -D_CRT_SECURE_NO_WARNINGS";; *) flags="$flags -D_GNU_SOURCE";; esac
  case $file in */port/platform_*|*/port/synthetic_*) flags="$flags -Wall -Wextra -Werror";; esac
  case $file in *.cpp) c="$ZIG c++ -std=c++20";; *) c="$ZIG cc -std=gnu17";; esac
  if $LOW $c -target "$target" $flags -O1 -c "$file" -o "$OUT/cross/$target/$name.o" > "$OUT/cross/$target/$name.log" 2>&1
  then echo "ok $file"; else echo "FAIL $file $OUT/cross/$target/$name.log"; fi
}
if wants cross; then
  ZIG=${ZIG:-zig}
  $ZIG version > /dev/null 2>&1 || { echo "no zig: set ZIG" >&2; exit 2; }
  rm -rf "$OUT/cross"; mkdir -p "$OUT/cross/include"
  # Only these two folders of a system are used, never all of its headers.
  sdl=$(find_sdl2); vulkan=$(find_vulkan)
  [ -n "$sdl" ] && [ -n "$vulkan" ] || { echo "SDL2 or Vulkan headers not found: set SDL2_INCLUDE and VULKAN_INCLUDE" >&2; exit 2; }
  ln -s "$sdl/SDL2" "$OUT/cross/include/SDL2"
  ln -s "$vulkan/vulkan" "$OUT/cross/include/vulkan"
  [ ! -d "$vulkan/vk_video" ] || ln -s "$vulkan/vk_video" "$OUT/cross/include/vk_video"
  python3 -B - "$PS3" > "$OUT/cross/include/ppu_recomp.h" <<'PY' || { fail "cross: no stub header"; exit 1; }
import sys
sys.path.insert(0, sys.argv[1] + "/tools")
import check_ppu_scaffold
sys.stdout.write(check_ppu_scaffold.stub_header())
PY
  # The functions the port calls by name. Declared only, and only for the compiler.
  {
    echo '#ifdef __cplusplus'; echo 'extern "C" {'
    cat "$ROOT"/port/*.cpp | grep -oE '\bfunc_[0-9A-F]{8}\b' | sort -u | sed 's/.*/void &(ppu_context*);/'
    echo '}'; echo '#endif'
  } >> "$OUT/cross/include/ppu_recomp.h"
  # Made from the game, so not in the repository. A stub, only if it is not there.
  echo '{0u, 0u, 0u},' > "$OUT/cross/include/gamelogic_links.inc"
  echo 0 > "$OUT/cross/include/dsp_signature.inc"
  FLAGS_ALL="-DPS3RECOMP_RSX_VULKAN -I$OUT/cross/include -I$PS3/include"
  for d in $LIBS; do FLAGS_ALL="$FLAGS_ALL -I$PS3/libs/$d"; done
  for d in runtime runtime/spu runtime/ppu runtime/memory runtime/syscalls runtime/platform; do FLAGS_ALL="$FLAGS_ALL -I$PS3/$d"; done
  FLAGS_ALL="$FLAGS_ALL -I$ROOT/port -I$ROOT/rust/include -I$ROOT/rust/shattered_spurs/include -I$ROOT/rust/shattered_platform/include"
  export ZIG_GLOBAL_CACHE_DIR=${ZIG_GLOBAL_CACHE_DIR:-$OUT/zigcache} ZIG_LOCAL_CACHE_DIR=${ZIG_LOCAL_CACHE_DIR:-$OUT/zigcache}
  export ZIG LOW OUT ROOT PS3 FLAGS_ALL
  export -f cross_one
  for target in x86_64-linux-gnu x86_64-windows-gnu; do
    mkdir -p "$OUT/cross/$target"
    {
      # The ARM64 fiber switch is for ARM64. host_posix.c says what it is for.
      find "$PS3/libs" "$PS3/runtime" \( -name '*.c' -o -name '*.cpp' \) -not -path '*/tests/*' -not -name 'host_fiber_aarch64.c' |
        case $target in *windows*) grep -v '/runtime/host/';; *) cat;; esac
      # Not gamelogic_table.cpp: it is a list of the recompiled functions.
      for f in port_extension.cpp audio_mixer_register.c rust_hooks.cpp platform_sdl2.cpp synthetic_boot.cpp; do echo "$ROOT/port/$f"; done
      [ $SKIP_WIP = 1 ] || for f in main.cpp frame_rate.cpp port_modules.cpp; do echo "$ROOT/port/$f"; done
    } | sort | sed "s|^|$target |"
  done > "$OUT/cross/files.txt"
  xargs -P "$JOBS" -L 1 bash -c 'echo "$1 $(cross_one "$1" "$2")"' _ < "$OUT/cross/files.txt" > "$OUT/cross/result.txt"
  for target in x86_64-linux-gnu x86_64-windows-gnu; do
    all=$(grep -c "^$target " "$OUT/cross/files.txt"); good=$(grep -c "^$target ok " "$OUT/cross/result.txt")
    if [ "$all" = "$good" ]; then pass "cross: $target, $good files"; else
      fail "cross: $target, $good of $all files"
      grep "^$target FAIL " "$OUT/cross/result.txt" | sort | while read -r _ _ file log; do
        echo "        $file"; grep -m 3 -E 'error:' "$log" | sed 's/^/          /'
      done
    fi
  done
  [ $SKIP_WIP = 0 ] || echo "--    cross: main.cpp, frame_rate.cpp and port_modules.cpp left out"
fi

# ---- rust ---------------------------------------------------------------------
# The build scripts look for recompiled code of the game beside the port. Here
# they always find an empty folder, as on a public machine.
mkdir -p "$OUT/no_game"
export SPURS_JOBS_DIR=$OUT/no_game RECOMP_DIR=$OUT/no_game GAMELOGIC_RECOMP_DIR=$OUT/no_game
export GAMELOGIC_IMAGE=$OUT/no_game/none EBOOT_IMAGE=$OUT/no_game/none
if wants rust; then
  for target in aarch64-apple-darwin x86_64-unknown-linux-gnu x86_64-pc-windows-msvc; do
    (
      bad=0
      for crate in shattered_core shattered_spurs shattered_platform; do
        [ -f "$ROOT/rust/$crate/Cargo.toml" ] || continue
        log=$OUT/rust_${crate}_$target.log
        if CARGO_TARGET_DIR=$OUT/target/check_$target $LOW cargo check --locked --all-targets --target $target \
             --manifest-path "$ROOT/rust/$crate/Cargo.toml" > "$log" 2>&1
        then pass "rust: $crate, $target"
        else echo "FAIL  rust: $crate, $target"; grep -m 5 -A 3 -E '^error' "$log" | sed 's/^/        /'; bad=1; fi
      done
      exit $bad
    ) > "$OUT/rust_$target.txt" & pids="${pids:-} $!"
  done
  for pid in $pids; do wait "$pid" || FAILED=1; done
  cat "$OUT"/rust_{aarch64-apple-darwin,x86_64-unknown-linux-gnu,x86_64-pc-windows-msvc}.txt
fi

# ---- synthetic ----------------------------------------------------------------
if wants synthetic; then
  B=$OUT/synthetic; rm -rf "$B"; mkdir -p "$B"
  CC=${CC:-clang} CXX=${CXX:-clang++} V=$PS3/libs/video
  system=$(uname -s)
  sdl=$(find_sdl2)
  [ -n "$sdl" ] || { echo "SDL2 not found: set SDL2_INCLUDE and SDL2_LIBS" >&2; exit 2; }
  inc="-I$PS3/include -I$V -I$ROOT/rust/shattered_platform/include -I$ROOT/rust/include"
  [ "$sdl" = /usr/include ] || inc="$inc -I$sdl"
  defs="-DSHATTERED_USE_SDL2 -DSYNTHETIC_WITH_CORE" common="-O1 -g $SANITIZE" cflags='-std=gnu17 -w'
  libs=${SDL2_LIBS:-$(sdl2-config --libs 2>/dev/null || echo "-L$(dirname "$sdl")/lib -lSDL2")}
  prefix=lib suffix=.a exe=$B/synthetic_boot
  case $system in
    Darwin) libs="$libs -framework AppKit -framework Carbon -framework ApplicationServices"; defs="$defs -DSYNTHETIC_WITH_APPLE";;
    Linux)  libs="$libs -lm -ldl -lpthread"; common="$common -D_GNU_SOURCE";;
    *)      # Git's bash on Windows, clang for the MSVC ABI. Rust uses the DLL runtime.
            prefix='' suffix=.lib exe=$exe.exe; common="$common -fms-runtime-lib=dll -D_CRT_SECURE_NO_WARNINGS"
            # intrin.h first, or SDL2's own _m_prefetch clashes with the one built into new clang.
            common="$common -include intrin.h"
            # In a Visual Studio shell, cargo would pick up Git's /usr/bin/link instead of a linker.
            export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=lld-link
            libs="$libs -fuse-ld=lld -lshell32 -lole32 -luser32 -lkernel32 -lntdll -luserenv -lws2_32 -ldbghelp -lbcrypt -lsynchronization";;
  esac
  sources='' objects=''
  if [ -n "$RUNTIME_LIB" ]; then
    sources="$PS3/runtime/host/host_stubs.c"; libs="$RUNTIME_LIB $libs"
    [ "$system" != Darwin ] || libs="$libs -framework Metal -framework VideoToolbox -framework CoreVideo -framework CoreMedia -framework QuartzCore -framework Foundation"
  else
    defs="$defs -DSYNTHETIC_ENGINE_ONLY"
    for f in rsx_draw_engine rsx_dispatch rsx_vertex_compact rsx_vertex_fetch rsx_texture_layout rsx_vp_decompiler rsx_fp_decompiler rsx_tiling; do sources="$sources $V/$f.c"; done
  fi
  if [ -n "$VULKAN" ]; then
    vulkan=$(find_vulkan)
    [ -n "$vulkan" ] || { echo "Vulkan headers not found: set VULKAN_INCLUDE" >&2; exit 2; }
    [ "$vulkan" = /usr/include ] || inc="$inc -I$vulkan"
    defs="$defs -DPS3RECOMP_RSX_VULKAN" sources="$sources $V/rsx_vulkan_backend.c"
    # With the whole runtime the translator and glslang come from there.
    [ -n "$RUNTIME_LIB" ] || sources="$sources $V/rsx_shader_spirv.cpp"
    if [ -n "${GLSLANG_LIBS:-}" ]; then defs="$defs -DPS3RECOMP_HAVE_SPIRV_TRANSLATION=1" libs="$libs $GLSLANG_LIBS"; fi
    [ -z "${GLSLANG_INCLUDE:-}" ] || inc="$inc -I$GLSLANG_INCLUDE"
  fi
  ours="$ROOT/port/synthetic_boot.cpp $ROOT/port/platform_sdl2.cpp"
  [ "$system" != Darwin ] || ours="$ours $ROOT/port/platform_apple.mm"

  build() {   # object, command...
    local o=$1; shift
    $LOW "$@" -c -o "$o" > "$o.log" 2>&1 || { echo "FAIL  synthetic: $(basename "$o" .o)"; grep -m 8 -E 'error|warning' "$o.log" | sed 's/^/        /'; return 1; }
  }
  pids=''
  for crate in shattered_platform shattered_core; do
    CARGO_TARGET_DIR=$OUT/target $LOW cargo build --locked --release --manifest-path "$ROOT/rust/$crate/Cargo.toml" > "$B/$crate.log" 2>&1 ||
      { echo "FAIL  synthetic: $crate"; tail -20 "$B/$crate.log"; exit 1; }
  done & pids="$pids $!"
  for crate in shattered_platform shattered_core; do objects="$objects $OUT/target/release/$prefix$crate$suffix"; done
  mine=''
  for f in $sources; do
    o=$B/$(basename "$f").o; mine="$mine $o"
    case $f in
      */rsx_vulkan_backend.c) build "$o" $CC $cflags $common $defs $inc -Drsx_draw_engine_set_backend=synthetic_set_backend "$f" & ;;
      *.cpp) build "$o" $CXX -std=c++20 -w $common $defs $inc "$f" & ;;
      *) build "$o" $CC $cflags $common $defs $inc "$f" & ;;
    esac
    pids="$pids $!"
  done
  for f in $ours; do
    o=$B/$(basename "$f").o; mine="$mine $o"; arc=''
    case $f in *.mm) arc=-fobjc-arc;; esac
    build "$o" $CXX -std=c++17 $arc -Wall -Wextra -Werror $common $defs $inc "$f" & pids="$pids $!"
  done
  # Homebrew's SDL2 loads SDL3 at run time and shows a dialog that waits for a click
  # if it is not found. With a sanitizer it looks beside the program only.
  if [ "$system" = Darwin ] && sdl3=$(brew --prefix sdl3 2>/dev/null) && [ -f "$sdl3/lib/libSDL3.dylib" ]; then
    ln -s "$sdl3/lib/libSDL3.dylib" "$B/libSDL3.dylib"
  fi
  run_it() {   # a test that hangs is a failed test
    local pid timer status
    $LOW "$exe" --work "$B/work" $VULKAN > "$B/run.log" 2> "$B/run.err" & pid=$!
    ( i=0; while [ $i -lt "${TIME_LIMIT:-180}" ]; do sleep 1; kill -0 $pid 2>/dev/null || exit 0; i=$((i + 1)); done
      echo "stopped after ${TIME_LIMIT:-180} seconds" >> "$B/run.err"; kill -9 $pid ) & timer=$!
    wait $pid; status=$?
    kill $timer 2>/dev/null; wait $timer 2>/dev/null
    return $status
  }
  built=1
  for pid in $pids; do wait "$pid" || built=0; done
  if [ $built = 1 ] && ! $LOW $CXX $common $mine $objects $libs -o "$exe" > "$B/link.log" 2>&1; then built=0; tail -20 "$B/link.log"; fi
  if [ $built = 0 ]; then fail "synthetic: build"
  elif run_it; then
    cat "$B/run.log"; pass "synthetic: $system, exit code 0"
  else
    status=$?; cat "$B/run.log"; tail -30 "$B/run.err"; fail "synthetic: $system, exit code $status"
  fi
fi

[ $FAILED = 0 ] && echo "all checks passed" || echo "some checks FAILED, logs in $OUT"
exit $FAILED
