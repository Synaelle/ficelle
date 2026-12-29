#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Makes the AppImage of the desktop app from its built program: a folder with
# the program, its desktop entry and icons, packed behind the small program
# that mounts it as it starts.
#   tools/appimage/build.sh PROGRAM VERSION
# PROGRAM is named like the build it is of, ficelle or ficelle-preview. The
# AppImage and its folder, which the Arch package is made from too, land in
# target/release/bundle/appimage, or in OUT_DIR when it is set.
# Needs mksquashfs, jq and curl.
set -euo pipefail

here=$(dirname "$(readlink -f "$0")")
# not from git: the build in Docker has the files alone
root=$(dirname "$(dirname "$here")")
program=$(readlink -f "${1:?the program, then the version}")
version=${2:?the version, like 1.0.0}
out=${OUT_DIR:-$root/target/release/bundle/appimage}
slug=$(basename "$program")
# the AppImage project's own, with everything in it: a system without FUSE 2
# runs it
runtimes=https://github.com/AppImage/type2-runtime/releases/download/20251108

case $(uname -m) in
  x86_64)
    arch=amd64
    runtime=runtime-x86_64
    sha256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
    ;;
  aarch64)
    arch=aarch64
    runtime=runtime-aarch64
    sha256=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444
    ;;
  *) echo "no AppImage for $(uname -m)" >&2; exit 1 ;;
esac

# the release's names are at the top of brand.json, the others in their own part
release=$(jq -r .slug "$root/packages/brand/brand.json")
name=$(jq -r --arg slug "$slug" '(., .preview, .dev) | select(.slug == $slug) | .displayName' \
  "$root/packages/brand/brand.json" | tr ' ' '-')
[ -n "$name" ] || { echo "no build is named $slug" >&2; exit 1; }
icons=$root/apps/client/src-tauri/icons${slug#"$release"}
file=${name}_${version}_$arch.AppImage

echo "== $file $(date +%T)"
# the same files under the same names each time: a second run writes over them
dir=$out/$name.AppDir
mkdir -p "$dir/usr/bin" "$dir/usr/lib" "$dir/usr/share/applications"
install -m755 "$program" "$dir/usr/bin/$slug"
sed -e "s/{{name}}/${name//-/ }/" -e "s/{{exec}}/$slug/" -e "s/{{icon}}/$slug/" \
  "$root/apps/client/src-tauri/linux/$slug.desktop" > "$dir/usr/share/applications/$name.desktop"
for icon in 32x32:32x32 128x128:128x128 256x256:128x128@2x; do
  install -Dm644 "$icons/${icon#*:}.png" "$dir/usr/share/icons/hicolor/${icon%:*}/apps/$slug.png"
done
missing=$(ldd "$program" | grep 'not found' || true)
[ -z "$missing" ] || { echo "$slug misses libraries: $missing" >&2; exit 1; }
# what a desktop on Wayland alone may lack: the program would not start. The
# first two go together, one of another version ends the program as it starts.
# The rest any desktop has, and the graphics drivers must be the system's
for library in libxkbcommon-x11.so.0 libxkbcommon.so.0 libxcb-xkb.so.1; do
  found=$(ldd "$program" | awk -v name="$library" '$1 == name { print $3 }')
  [ -n "$found" ] || { echo "$slug does not use $library any more" >&2; exit 1; }
  install -m644 "$found" "$dir/usr/lib/$library"
done
ln -sfn "usr/bin/$slug" "$dir/AppRun"
ln -sfn "usr/share/applications/$name.desktop" "$dir/$name.desktop"
ln -sfn "usr/share/icons/hicolor/256x256/apps/$slug.png" "$dir/$slug.png"
ln -sfn "$slug.png" "$dir/.DirIcon"

cached=$root/target/$runtime
if ! sha256sum --check --status <<< "$sha256  $cached" 2> /dev/null; then
  echo "== download $runtime $(date +%T)"
  mkdir -p "$root/target"
  curl --proto '=https' --tlsv1.2 -sSfL --retry 3 --max-time 120 -o "$cached" "$runtimes/$runtime"
  sha256sum --check --quiet <<< "$sha256  $cached"
fi
# the folder is packed after the room the runtime takes, which goes there last
mksquashfs "$dir" "$out/$file" -offset "$(stat -c %s "$cached")" -root-owned -noappend \
  -no-progress -quiet -comp zstd -Xcompression-level 19 -b 1M
dd if="$cached" of="$out/$file" conv=notrunc status=none
chmod 755 "$out/$file"
echo "== $out/$file, $(stat -c %s "$out/$file") bytes"
