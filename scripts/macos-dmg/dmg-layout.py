"""Sets, or checks, the Finder window of a mounted PSF disk image.

The window shows the app and a link to Applications side by side on a
picture that says to drag one onto the other. The layout is written into
the volume's .DS_Store directly, so no Finder and no AppleScript run while
the image is built:

    python dmg-layout.py <mounted volume> <app name> [--verify]

The positions are kept in step with make-backgrounds.py.
"""
import argparse
from pathlib import Path
import subprocess
import tempfile

from ds_store import DSStore
from mac_alias import Alias

WIDTH, HEIGHT = 640, 440
APP_X, APPLICATIONS_X, ICON_Y = 170, 470, 196
# The window is the picture's size, with room for its title bar above.
BOUNDS = "{{200, 120}, {%d, %d}}" % (WIDTH, HEIGHT + 28)
BACKGROUND = ".background/background.tiff"


def positions(app):
    return {f"{app}.app": (APP_X, ICON_Y), "Applications": (APPLICATIONS_X, ICON_Y)}


def configure(volume, app):
    # mac_alias asks macOS for the mount point, which resolves /var to
    # /private/var: the same path keeps the alias on this volume.
    background = (volume / BACKGROUND).resolve(strict=True)
    with DSStore.open(str(volume / ".DS_Store"), "w+") as store:
        store["."]["vSrn"] = ("long", 1)
        store["."]["icvl"] = ("type", b"icnv")
        store["."]["bwsp"] = {
            "WindowBounds": BOUNDS,
            "ShowToolbar": False,
            "ShowStatusBar": False,
            "ShowPathbar": False,
            "ShowSidebar": False,
            "ShowTabView": False,
            "ContainerShowSidebar": False,
        }
        store["."]["icvp"] = {
            "viewOptionsVersion": 1,
            "backgroundType": 2,
            # Finder refuses icon-view settings that leave out the color,
            # even with a picture.
            "backgroundColorRed": 1.0,
            "backgroundColorGreen": 1.0,
            "backgroundColorBlue": 1.0,
            "backgroundImageAlias": Alias.for_file(str(background)).to_bytes(),
            "iconSize": 112.0,
            "textSize": 13.0,
            "labelOnBottom": True,
            "arrangeBy": "none",
            "showItemInfo": False,
            "showIconPreview": False,
            "gridOffsetX": 0.0,
            "gridOffsetY": 0.0,
            "gridSpacing": 100.0,
            "scrollPositionX": 0.0,
            "scrollPositionY": 0.0,
        }
        for name, position in positions(app).items():
            store[name]["Iloc"] = position


def verify(volume, app):
    background = (volume / BACKGROUND).resolve(strict=True)
    with DSStore.open(str(volume / ".DS_Store"), "r") as store:
        assert store["."]["bwsp"]["WindowBounds"] == BOUNDS
        assert store["."]["icvl"] == (b"type", b"icnv")
        view = store["."]["icvp"]
        assert view["backgroundType"] == 2 and view["arrangeBy"] == "none"
        alias = Alias.from_bytes(view["backgroundImageAlias"])
        # The alias must point into this image, not at the build machine.
        assert alias.target.posix_path == "/" + BACKGROUND, alias.target.posix_path
        assert alias.target.cnid == background.stat().st_ino
        # Reading our own record proves little: ask macOS to resolve it.
        with tempfile.TemporaryDirectory() as work:
            record = Path(work) / "background.alias"
            record.write_bytes(view["backgroundImageAlias"])
            subprocess.run(
                ["xcrun", "swift", str(Path(__file__).with_name("verify-dmg-alias.swift")),
                 str(record), str(background)],
                check=True,
            )
        for name, position in positions(app).items():
            assert store[name]["Iloc"] == position, name
            assert (volume / name).exists(), name
    print(f"Finder layout checked: {app} and Applications on the background.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("volume", type=Path)
    parser.add_argument("app", help="the app's name, without .app")
    parser.add_argument("--verify", action="store_true")
    args = parser.parse_args()
    if not args.verify:
        configure(args.volume, args.app)
    verify(args.volume, args.app)
