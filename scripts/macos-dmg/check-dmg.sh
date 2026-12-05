#!/bin/bash
# Checks a disk image build-dmg.sh made, mounted read-only: the app as it
# was given, a link to /Applications, and the Finder layout and background.
#
#   check-dmg.sh <image.dmg> <app it was made from> <guard|studio>
set -euo pipefail
if [ "$(uname -s)" != Darwin ] || [ $# -ne 3 ]; then
    echo "usage (macOS): $0 <image.dmg> <app> <guard|studio>" >&2
    exit 64
fi
here=$(cd "$(dirname "$0")" && pwd)
image=$1
app=$2
background=$3
name=$(basename "$app" .app)
hdiutil verify -quiet "$image"
work=$(mktemp -d)
mount="$work/volume"
attached=''
cleanup() {
    if [ -n "$attached" ]; then
        hdiutil detach -quiet "$mount" || hdiutil detach -quiet -force "$mount" || true
    fi
    rm -rf "$work"
}
trap cleanup EXIT
mkdir "$mount"
hdiutil attach -quiet -readonly -nobrowse -noautoopen -mountpoint "$mount" "$image"
attached=1
test -L "$mount/Applications"
test "$(readlink "$mount/Applications")" = /Applications
test -s "$mount/.background/background.tiff"
codesign --verify --deep --strict "$mount/$name.app"
# The app is the one given, byte for byte, signature and ticket included.
diff -r "$app" "$mount/$name.app"
if [ -z "${PSF_DMG_PYTHON:-}" ]; then
    python3 -m venv "$work/python"
    "$work/python/bin/python" -m pip install --quiet --disable-pip-version-check -r "$here/requirements.txt"
    PSF_DMG_PYTHON="$work/python/bin/python"
fi
"$PSF_DMG_PYTHON" "$here/dmg-layout.py" --verify "$mount" "$name"
echo "Checked $image: $name.app, Applications and the Finder layout."
