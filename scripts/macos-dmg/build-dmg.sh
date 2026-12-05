#!/bin/bash
# Builds a disk image that installs a Mac app by dragging it onto
# Applications: the app beside a link to /Applications, on a background
# that says what to do, with the app's icon as the volume's.
#
#   build-dmg.sh <app> <image.dmg> <background name> [signing identity]
#
# <background name> is "guard" or "studio": the pictures in this folder.
# The identity signs the image; "-" or none leaves it unsigned, as a local
# build is. Notarizing is the release workflow's, after this. The finished
# image is checked by check-dmg.sh before this ends.
set -euo pipefail
if [ "$(uname -s)" != Darwin ] || [ $# -lt 3 ] || [ $# -gt 4 ] || [ ! -d "$1" ]; then
    echo "usage (macOS): $0 <app> <image.dmg> <guard|studio> [identity]" >&2
    exit 64
fi
here=$(cd "$(dirname "$0")" && pwd)
app=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
image=$2
background=$3
identity=${4:--}
name=$(basename "$app" .app)
test -f "$here/background-$background.png" || {
    echo "No background named $background in $here" >&2
    exit 64
}
python3 -c 'import sys; sys.exit("Building the disk image needs Python 3.10 or newer.") if sys.version_info < (3, 10) else None'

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

# The two small libraries that write Finder's records, apart from the
# Python the Mac has.
python3 -m venv "$work/python"
"$work/python/bin/python" -m pip install --quiet --disable-pip-version-check -r "$here/requirements.txt"
export PSF_DMG_PYTHON="$work/python/bin/python"

stage="$work/stage"
mkdir -p "$stage/.background"
# ditto keeps the app's signature and its stapled ticket.
ditto "$app" "$stage/$name.app"
ln -s /Applications "$stage/Applications"
# One TIFF with the picture at 1x and 2x, so Retina displays draw it sharply.
tiffutil -cathidpicheck "$here/background-$background.png" "$here/background-$background@2x.png" \
    -out "$stage/.background/background.tiff" 2>/dev/null
icon=$(plutil -extract CFBundleIconFile raw "$app/Contents/Info.plist" 2>/dev/null || true)
if [ -n "$icon" ]; then
    case $icon in *.icns) ;; *) icon="$icon.icns" ;; esac
    if [ -f "$app/Contents/Resources/$icon" ]; then
        cp "$app/Contents/Resources/$icon" "$stage/.VolumeIcon.icns"
    fi
fi

size=$(du -sm "$stage" | cut -f1)
hdiutil create -quiet -volname "$name" -srcfolder "$stage" -fs HFS+ -format UDRW \
    -size "$((size + 40))m" "$work/writable.dmg"
mkdir "$mount"
hdiutil attach -quiet -readwrite -nobrowse -noautoopen -mountpoint "$mount" "$work/writable.dmg"
attached=1
"$PSF_DMG_PYTHON" "$here/dmg-layout.py" "$mount" "$name" >&2
# The volume's own icon, when there is one: the Finder flag that says to
# use .VolumeIcon.icns.
if [ -f "$mount/.VolumeIcon.icns" ] && command -v SetFile >/dev/null; then
    SetFile -a C "$mount"
fi
sync
hdiutil detach -quiet "$mount"
attached=''
mkdir -p "$(dirname "$image")"
rm -f "$image"
hdiutil convert -quiet "$work/writable.dmg" -format UDZO -imagekey zlib-level=9 -o "$image"
if [ "$identity" != "-" ]; then
    codesign --force --timestamp --sign "$identity" "$image" >&2
fi
bash "$here/check-dmg.sh" "$image" "$app" "$background" >&2
echo "$image"
