#!/bin/sh
# Installs PSF Studio from this folder for the person running it, into
# ~/.local: the programs in ~/.local/bin, and the menu entry and icons that
# let a desktop start Studio and hand it psf-studio:// links from PSF Guard.
# Run it as root with PREFIX=/usr/local to install for everyone.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
prefix=${PREFIX:-$HOME/.local}
install -Dm755 "$here/bin/psf-studio" "$prefix/bin/psf-studio"
install -Dm755 "$here/bin/psf-studio-mcp" "$prefix/bin/psf-studio-mcp"
install -Dm644 "$here/share/applications/psf-studio.desktop" \
    "$prefix/share/applications/psf-studio.desktop"
for size in 32x32 128x128 256x256; do
    install -Dm644 "$here/share/icons/hicolor/$size/apps/psf-studio.png" \
        "$prefix/share/icons/hicolor/$size/apps/psf-studio.png"
done
install -Dm644 "$here/share/icons/hicolor/scalable/apps/psf-studio.svg" \
    "$prefix/share/icons/hicolor/scalable/apps/psf-studio.svg"
# Links from PSF Guard's "Open in PSF Studio" go to this Studio.
command -v update-desktop-database >/dev/null && update-desktop-database -q "$prefix/share/applications" || true
if command -v xdg-mime >/dev/null; then
    mkdir -p "${XDG_CONFIG_HOME:-$HOME/.config}"
    xdg-mime default psf-studio.desktop x-scheme-handler/psf-studio || true
fi
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t "$prefix/share/icons/hicolor" || true
echo "PSF Studio is installed in $prefix/bin. Start it from your applications menu."
case ":$PATH:" in *":$prefix/bin:"*) ;; *) echo "Add $prefix/bin to PATH to run psf-studio from a terminal." ;; esac
