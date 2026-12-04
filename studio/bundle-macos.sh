#!/bin/sh
# Builds PSF Studio.app from the release build: the editor, its local MCP server,
# its icon (see generate-icons.sh), and an Info.plist that makes the app the
# handler of psf-studio:// links. The app needs no other program: it reads
# stacks, prepares pictures and runs the processing tools itself.
#
# Usage: studio/bundle-macos.sh [OUTPUT_FOLDER]
#
# PSF_STUDIO_VERSION sets the app's version (default 0.0.0). With
# PSF_STUDIO_SIGN_IDENTITY the app is signed for the hardened runtime with a
# secure timestamp, as notarization asks of code inside PSF Guard.app; "-"
# signs it ad hoc for a local build.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
out=${1:-"${CARGO_TARGET_DIR:-$here/target}/release"}
app="$out/PSF Studio.app"

(cd "$here" && cargo build --release -p psf-studio -p psf-studio-mcp)
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$here/icons/icon.icns" "$app/Contents/Resources/psf-studio.icns"
target="${CARGO_TARGET_DIR:-$here/target}"
cp "$target/release/psf-studio" "$target/release/psf-studio-mcp" "$app/Contents/MacOS/"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>psf-studio</string>
<key>CFBundleIdentifier</key><string>com.psfguard.studio</string>
<key>CFBundleName</key><string>PSF Studio</string>
<key>CFBundleDisplayName</key><string>PSF Studio</string>
<key>CFBundleIconFile</key><string>psf-studio</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>__VERSION__</string>
<key>CFBundleVersion</key><string>__VERSION__</string>
<key>NSHighResolutionCapable</key><true/>
<key>CFBundleURLTypes</key>
<array><dict>
<key>CFBundleURLName</key><string>com.psfguard.studio.open</string>
<key>CFBundleURLSchemes</key><array><string>psf-studio</string></array>
</dict></array>
</dict></plist>
PLIST
# The app must run on a Mac with nothing else installed, so Studio may link
# only the system's own libraries. Homebrew's would load on this computer
# and fail on another one.
for program in psf-studio psf-studio-mcp; do
    outside=$(otool -L "$app/Contents/MacOS/$program" | tail -n +2 |
        awk '{print $1}' | grep -v -e '^/System/' -e '^/usr/lib/' || true)
    if [ -n "$outside" ]; then
        echo "$program links libraries macOS does not include:" >&2
        echo "$outside" >&2
        exit 1
    fi
done
version=${PSF_STUDIO_VERSION:-0.0.0}
sed -i '' "s/__VERSION__/$version/g" "$app/Contents/Info.plist"
identity=${PSF_STUDIO_SIGN_IDENTITY:-}
if [ -n "$identity" ]; then
    helper="$app/Contents/MacOS/psf-studio-mcp"
    if [ "$identity" = "-" ]; then
        codesign --force --sign - "$helper" >&2
        codesign --force --sign - "$app" >&2
    else
        codesign --force --options runtime --timestamp --sign "$identity" "$helper" >&2
        codesign --force --options runtime --timestamp \
            --entitlements "$here/Entitlements.plist" \
            --sign "$identity" "$app" >&2
    fi
    codesign --verify --deep --strict --verbose=1 "$app" >&2
fi
echo "$app"
