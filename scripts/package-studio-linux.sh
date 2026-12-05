#!/bin/bash
# Builds PSF Studio's Linux archive, `psf-studio-<version>-linux-<arch>.tar.gz`,
# in target/release/studio-linux: PSF Studio and its MCP helper, the menu
# entry that registers psf-studio:// links, the icons, and install.sh, which
# installs them for one person or, with PREFIX, for everyone.
#
# Studio draws with Vulkan through the computer's own GPU driver and opens
# its window on X11 or Wayland, so the archive carries no libraries: the
# system provides libxkbcommon, the Vulkan loader and a driver. With
# appimagetool on PATH it also builds an AppImage of the same programs.
#
# Run on Linux from the repository root. Prints the archive's path.
set -euo pipefail
test "$(uname -s)" = Linux || { echo "Run this on Linux." >&2; exit 1; }
version=$(python3 -c "import json; print(json.load(open('tauri.conf.json'))['version'])")
version=${version%%-*}
arch=$(uname -m)
(cd studio && cargo build --release --locked -p psf-studio -p psf-studio-mcp >&2)
out="$PWD/target/release/studio-linux"
name="psf-studio-$version-linux-$arch"
stage="$out/$name"
rm -rf "$stage"
mkdir -p "$stage/bin" "$stage/share/applications"
# The release profile keeps debug lines for crash reports; the archive
# leaves them out.
for program in psf-studio psf-studio-mcp; do
    objcopy --strip-debug "studio/target/release/$program" "$stage/bin/$program"
done
cp studio/packaging/linux/psf-studio.desktop "$stage/share/applications/"
for size in 32x32 128x128; do
    install -Dm644 "studio/icons/$size.png" "$stage/share/icons/hicolor/$size/apps/psf-studio.png"
done
install -Dm644 "studio/icons/128x128@2x.png" "$stage/share/icons/hicolor/256x256/apps/psf-studio.png"
install -Dm644 studio/icons/psf-studio.svg "$stage/share/icons/hicolor/scalable/apps/psf-studio.svg"
install -m755 studio/packaging/linux/install.sh "$stage/install.sh"
cp studio/README.md "$stage/README.md"
tar -C "$out" -czf "$out/$name.tar.gz" "$name"

if command -v appimagetool >/dev/null; then
    appdir="$out/PSF_Studio.AppDir"
    rm -rf "$appdir"
    mkdir -p "$appdir/usr"
    cp -R "$stage/bin" "$stage/share" "$appdir/usr/"
    cp "$stage/share/applications/psf-studio.desktop" "$appdir/"
    cp studio/icons/128x128@2x.png "$appdir/psf-studio.png"
    printf '#!/bin/sh\nhere=$(dirname "$(readlink -f "$0")")\nexec "$here/usr/bin/psf-studio" "$@"\n' > "$appdir/AppRun"
    chmod +x "$appdir/AppRun"
    ARCH="$arch" appimagetool --no-appstream "$appdir" "$out/PSF-Studio-$version-linux-$arch.AppImage" >&2
fi
echo "$out/$name.tar.gz"
