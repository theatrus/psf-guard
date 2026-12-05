"""Draws the Finder backgrounds of PSF Guard's and PSF Studio's disk images.

The pictures are committed; run this again after changing the words or the
layout, with Pillow, and pass a font when the default is not on this Mac:

    python3 scripts/macos-dmg/make-backgrounds.py [--font PATH]

Each picture is written at 1x and at 2x; build-dmg.sh combines the two into
one TIFF, which Finder draws sharply on a Retina display.
The icons themselves are Finder's: the picture only leaves room for them at
the places dmg-layout.py gives.
"""
import argparse
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

# Kept in step with dmg-layout.py.
WIDTH, HEIGHT = 640, 440
APP_X, APPLICATIONS_X, ICON_Y = 170, 470, 196

parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
parser.add_argument("--font", type=Path, default=Path("/System/Library/Fonts/SFNS.ttf"))
args = parser.parse_args()

PICTURES = {
    "guard": (
        "PSF Guard",
        "Drag PSF Guard onto the Applications folder.",
        "PSF Studio comes with it, inside PSF Guard.",
    ),
    "studio": (
        "PSF Studio",
        "Drag PSF Studio onto the Applications folder.",
        "Then open it from Applications. You can eject this disk.",
    ),
}


def font(size, weight, scale):
    face = ImageFont.truetype(str(args.font), size * scale)
    try:
        face.set_variation_by_name(weight)
    except (OSError, ValueError):
        pass
    return face


def draw(name, title, action, after, scale):
    image = Image.new("RGB", (WIDTH * scale, HEIGHT * scale), "#f3f5fa")
    pen = ImageDraw.Draw(image)

    def at(*values):
        return tuple(round(value * scale) for value in values)

    def text(x, y, words, size, weight="Regular", color="#192638", anchor="lt"):
        pen.text(at(x, y), words, font=font(size, weight, scale), fill=color, anchor=anchor)

    text(36, 30, title, 30, "Bold")
    text(37, 72, "Drag to install", 18, color="#506079")
    # The card Finder's two icons sit on.
    pen.rounded_rectangle(at(24, 112, WIDTH - 24, 312), 16 * scale, fill="white",
                          outline="#d9dfeb", width=scale)
    # An arrow from the app to Applications, between the icons.
    left, right = APP_X + 84, APPLICATIONS_X - 84
    pen.line(at(left, ICON_Y, right - 14, ICON_Y), fill="#4056bc", width=6 * scale)
    pen.polygon([at(right, ICON_Y), at(right - 22, ICON_Y - 14), at(right - 22, ICON_Y + 14)],
                fill="#4056bc")
    text(WIDTH / 2, 342, action, 17, "Semibold", anchor="mt")
    text(WIDTH / 2, 372, after, 15, color="#506079", anchor="mt")
    return image


here = Path(__file__).parent
for name, (title, action, after) in PICTURES.items():
    for scale, suffix in ((1, ""), (2, "@2x")):
        path = here / f"background-{name}{suffix}.png"
        draw(name, title, action, after, scale).save(path, optimize=True)
        print(path)
