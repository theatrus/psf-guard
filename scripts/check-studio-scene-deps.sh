#!/usr/bin/env bash
# Checks that crates/shared/psf-studio-scene depends on no window toolkit.
#
# PSF Guard's server builds the crate and has no window to draw in, so the
# crate must not depend on GPUI, a windowing crate, PSF Studio's canvas
# (psf-studio-render) or psf-studio-color. Seiza's GPU compositor (wgpu with
# no window) is allowed; wgpu itself brings raw-window-handle, which only
# describes a window and opens none.
#
# It checks the crate in PSF Guard's workspace with every feature on, and in
# PSF Studio's workspace with the features PSF Studio turns on.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
forbidden='^(gpui|gpui_[a-z_]+|winit|psf-studio-render|psf-studio-color|psf-studio|objc2-app-kit|cocoa) '

check() {
    local workspace="$1"
    shift
    local tree
    tree="$(cd "$workspace" && cargo tree --locked -p psf-studio-scene "$@" --edges normal,build --prefix none)"
    local found
    found="$(printf '%s\n' "$tree" | grep -E "$forbidden" | sort -u || true)"
    if [ -n "$found" ]; then
        echo "psf-studio-scene must not depend on these crates (in $workspace):" >&2
        printf '%s\n' "$found" >&2
        exit 1
    fi
}

check "$root" --all-features
check "$root/studio"
echo "psf-studio-scene depends on no window toolkit."
