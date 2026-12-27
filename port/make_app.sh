#!/bin/bash
# make_app.sh OUT_DIR EXECUTABLE EBOOT LOGIC PS3_GAME SDL3_DYLIB
# The historical [OUT_DIR] form still packages a local development build.
set -euo pipefail
W="$(cd "$(dirname "$0")/.." && pwd)"; OUT="${1:-$W/dist}"; NAME="Shattered Dimensions"
shaders=
if [[ $# == 6 ]]; then
  binary="$2"; eboot="$3"; logic="$4"; GAME="$5"; sdl3="$6"
elif [[ $# -le 1 ]]; then
  binary="$W/port/build/ShatteredPort"; eboot="$W/game_code/EBOOT.elf"
  logic="$W/analysis/gl/GameLogic_image.bin"; GAME="$(readlink "$W/run/vfs/PS3_GAME")"
  shaders="$W/analysis/shaders.bin"; sdl3=/opt/homebrew/opt/sdl3/lib/libSDL3.0.dylib
else
  echo 'Usage: make_app.sh OUT_DIR EXECUTABLE EBOOT LOGIC PS3_GAME SDL3_DYLIB' >&2
  exit 2
fi
mkdir -p "$OUT"
APP="$OUT/$NAME.app"
stage="$(mktemp -d "$OUT/.package.XXXXXXXX")"
OLD="$stage/previous.app"; NEW="$stage/new.app"; C="$NEW/Contents"; I="$stage/icon"
cleanup() {
  if [[ -e "$OLD" ]]; then
    if [[ -e "$APP" || -L "$APP" ]] || ! mv "$OLD" "$APP"; then
      echo "Previous bundle preserved at $OLD" >&2
      return 1
    fi
  fi
  rm -rf "$stage"
}
trap cleanup EXIT
mkdir -p "$C/MacOS" "$C/Frameworks" "$C/Resources" "$I"
cp "$binary" "$C/MacOS/ShatteredDimensions"
cp "$eboot" "$C/Resources/EBOOT.elf"
cp "$logic" "$C/Resources/GameLogic.bin"
if [[ -n "$shaders" && -e "$shaders" ]]; then cp "$shaders" "$C/Resources/Shaders.bin"; fi

# icon: the disc's own ICON0.PNG, centred on a square
S="$I/icon.iconset"; mkdir "$S"
sips -s format png --padToHeightWidth 512 512 --padColor 101418 "$GAME/ICON0.PNG" --out "$I/sq.png" >/dev/null
for n in 16 32 128 256 512; do sips -z $n $n "$I/sq.png" --out "$S/icon_${n}x${n}.png" >/dev/null
  sips -z $((n*2)) $((n*2)) "$I/sq.png" --out "$S/icon_${n}x${n}@2x.png" >/dev/null; done
iconutil -c icns "$S" -o "$C/Resources/icon.icns"; rm -rf "$I"

# every non-system library, recursively, renamed to @rpath
copy_libs() {
  local f="$1" original="$2" l r n links libdir paths
  paths="$(otool -l "$original" | awk '/cmd LC_RPATH$/ {want=1; next}
      want && /path / {sub(/^ *path /,""); sub(/ \(offset [0-9]+\)$/,""); print; want=0}')"
  links="$(otool -L "$f")"
  while IFS= read -r l; do
    n="$(basename "$l")"
    [[ "$n" != "$(basename "$f")" ]] || continue
    r="$l"
    case "$l" in
      @loader_path/*) r="$(dirname "$original")/${l#@loader_path/}";;
      @executable_path/*) r="$(dirname "$binary")/${l#@executable_path/}";;
      @rpath/*)
        r="$(brew --prefix)/lib/${l#@rpath/}"
        while IFS= read -r libdir; do
          case "$libdir" in
            @loader_path*) libdir="$(dirname "$original")${libdir#@loader_path}";;
            @executable_path*) libdir="$(dirname "$binary")${libdir#@executable_path}";;
            /*) ;;
            *) continue;;
          esac
          if [[ -f "$libdir/${l#@rpath/}" ]]; then r="$libdir/${l#@rpath/}"; break; fi
        done <<< "$paths"
        ;;
    esac
    [[ -f "$r" ]] || {
      echo "Cannot find $l, required by $f." >&2
      return 1
    }
    install_name_tool -change "$l" "@rpath/$n" "$f"
    if [[ -e "$C/Frameworks/$n" ]]; then
      [[ "$r" -ef "$stage/origins/$n" ]] || { echo "Conflicting libraries named $n" >&2; return 1; }
    else
      ln -s "$r" "$stage/origins/$n"
      cp -L "$r" "$C/Frameworks/$n"
      chmod u+w "$C/Frameworks/$n"
      install_name_tool -id "@rpath/$n" "$C/Frameworks/$n"
      copy_libs "$C/Frameworks/$n" "$r"
    fi
  done < <(awk 'NR > 1 {sub(/^[[:space:]]+/, ""); sub(/ \(compatibility version .*$/, "")}
                 NR > 1 && !/^\/(usr\/lib|System)\//' <<< "$links")
  # Do not let the build machine's runpaths take precedence over Frameworks.
  while IFS= read -r libdir; do
    if [[ -n "$libdir" ]]; then install_name_tool -delete_rpath "$libdir" "$f"; fi
  done <<< "$paths"
}
mkdir "$stage/origins"
copy_libs "$C/MacOS/ShatteredDimensions" "$binary"
# sdl2-compat loads SDL3 dynamically, looking beside itself first.
if [[ -f "$C/Frameworks/libSDL2-2.0.0.dylib" && ! -e "$C/Frameworks/libSDL3.0.dylib" ]]; then
  cp -L "$sdl3" "$C/Frameworks/libSDL3.0.dylib"
  chmod u+w "$C/Frameworks/libSDL3.0.dylib"
  install_name_tool -id "@rpath/libSDL3.0.dylib" "$C/Frameworks/libSDL3.0.dylib"
  ln -s "$sdl3" "$stage/origins/libSDL3.0.dylib"
  copy_libs "$C/Frameworks/libSDL3.0.dylib" "$sdl3"
fi
install_name_tool -add_rpath "@executable_path/../Frameworks" "$C/MacOS/ShatteredDimensions"

cat > "$C/Info.plist" <<P
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>$NAME</string>
<key>CFBundleDisplayName</key><string>$NAME</string>
<key>CFBundleIdentifier</key><string>local.port.shattered-dimensions</string>
<key>CFBundleVersion</key><string>1</string>
<key>CFBundleShortVersionString</key><string>0.1</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleExecutable</key><string>ShatteredDimensions</string>
<key>CFBundleIconFile</key><string>icon</string>
<key>LSMinimumSystemVersion</key><string>14.0</string>
<key>LSApplicationCategoryType</key><string>public.app-category.action-games</string>
<key>LSSupportsGameMode</key><true/>
<key>GCSupportsGameMode</key><true/>
<key>NSHighResolutionCapable</key><true/>
<key>NSDownloadsFolderUsageDescription</key><string>The game reads your PS3_GAME folder, which is in Downloads.</string>
</dict></plist>
P
plutil -insert PortGameFolder -string "$GAME" "$C/Info.plist"
for f in "$C/Frameworks/"*.dylib; do
  [[ -f "$f" ]] || continue
  codesign -f -s - "$f"
done
# sdl2-compat opens @loader_path/libSDL3.dylib via dlopen.
if [[ -f "$C/Frameworks/libSDL3.0.dylib" && ! -e "$C/Frameworks/libSDL3.dylib" ]]; then
  ln -s libSDL3.0.dylib "$C/Frameworks/libSDL3.dylib"
fi
codesign -f -s - "$NEW"
codesign --verify --deep --strict "$NEW"
if [[ -e "$APP" || -L "$APP" ]]; then
  if [[ -L "$APP" || ! -d "$APP" || "$(plutil -extract CFBundleIdentifier raw "$APP/Contents/Info.plist")" != local.port.shattered-dimensions ]]; then
    echo "Refusing to replace an unrelated destination at $APP" >&2
    exit 1
  fi
  mv "$APP" "$OLD"
fi
mv "$NEW" "$APP"
if [[ -e "$OLD" ]]; then rm -rf "$OLD"; fi
du -sh "$APP"
