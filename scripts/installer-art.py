# Draws the installer artwork into packaging/installer: the dmg window background and the Windows
# installers' images (NSIS header and sidebar, WiX banner and dialog). Needs Pillow.
#   python3 scripts/installer-art.py
# The dmg icon positions in Cargo.toml ([package.metadata.packager.dmg]) match APP and APPS here.
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "packaging" / "installer"
FONTS = ROOT / "assets" / "fonts"
ICON = ROOT / "packaging" / "icons" / "128x128@2x.png"
S = 4  # drawn at 4x, then scaled down so lines are smooth

TEAL, TEAL_SOFT = (11, 128, 119), (58, 209, 197)
DARK, DARK_RING, LIGHT = (13, 48, 55), (21, 67, 75), (233, 244, 243)  # the dark teal panel of every installer
APP, APPS = (170, 230), (490, 230)  # icon centres in the 660 x 400 dmg window


def font(name, px):
    return ImageFont.truetype(str(FONTS / name), px * S)


def rings(d, w, h, cx, cy, rw, rh, step, count, width, colour):
    """Nested rounded rectangles around (cx, cy), like roughing rings, clipped by the image."""
    for i in range(count):
        a, b = rw + i * step, rh + i * step
        d.rounded_rectangle([(cx - a) * S, (cy - b) * S, (cx + a) * S, (cy + b) * S], radius=(30 + i * step) * S, outline=colour, width=width * S)


def canvas(w, h, colour=DARK):
    return Image.new("RGB", (w * S, h * S), colour)


def done(im, w, h, name):
    OUT.mkdir(parents=True, exist_ok=True)
    im = im.resize((w, h), Image.LANCZOS)
    im.save(OUT / name)
    print("wrote", OUT / name, im.size)


def dmg():
    w, h = 660, 400
    im = canvas(w, h)
    d = ImageDraw.Draw(im)
    rings(d, w, h, w / 2, h + 20, 250, 10, 7, 10, 1, DARK_RING)
    # A light strip behind the icons, so Finder's dark icon labels stay readable.
    d.rounded_rectangle([24 * S, 146 * S, (w - 24) * S, 334 * S], radius=18 * S, fill=LIGHT)
    icon = Image.open(ICON).convert("RGBA").resize((44 * S, 44 * S), Image.LANCZOS)
    title, sub = font("Saira-SemiBold.ttf", 34), font("Saira-Regular.ttf", 17)
    tw = d.textlength("SlicerCam", font=title)
    x = (w * S - (44 * S + 12 * S + tw)) / 2
    im.paste(icon, (int(x), 40 * S), icon)
    d.text((x + 56 * S, 62 * S), "SlicerCam", font=title, fill=LIGHT, anchor="lm")
    d.text((w * S / 2, 112 * S), "Drag SlicerCam to Applications", font=sub, fill=TEAL_SOFT, anchor="mm")
    # The arrow from the app to the Applications folder.
    y, x0, x1 = APP[1] * S, (APP[0] + 85) * S, (APPS[0] - 85) * S
    d.line([(x0, y), (x1, y)], fill=TEAL, width=7 * S)
    d.line([(x1 - 22 * S, y - 22 * S), (x1, y), (x1 - 22 * S, y + 22 * S)], fill=TEAL, width=7 * S, joint="curve")
    for p in [(x0, y), (x1, y), (x1 - 22 * S, y - 22 * S), (x1 - 22 * S, y + 22 * S)]:
        d.ellipse([p[0] - 3.5 * S, p[1] - 3.5 * S, p[0] + 3.5 * S, p[1] + 3.5 * S], fill=TEAL)
    done(im, w, h, "dmg-background.png")


def windows():
    icon = Image.open(ICON).convert("RGBA")
    # NSIS sidebar (welcome and finish pages) and WiX dialog (left 164 px of the welcome page).
    for name, w, h in [("nsis-sidebar.bmp", 164, 314), ("wix-dialog.bmp", 493, 312)]:
        im = canvas(w, h)
        d = ImageDraw.Draw(im)
        rings(d, w, h, 82, h + 40, 40, 40, 10, 24, 1, DARK_RING)
        ic = icon.resize((72 * S, 72 * S), Image.LANCZOS)
        im.paste(ic, (46 * S, 56 * S), ic)
        d.text((82 * S, 158 * S), "SlicerCam", font=font("Saira-SemiBold.ttf", 22), fill=LIGHT, anchor="mm")
        d.text((82 * S, 182 * S), "CNC CAM", font=font("Saira-Regular.ttf", 12), fill=TEAL_SOFT, anchor="mm")
        if w > 164:  # WiX draws its text on the right: keep that part plain.
            d.rectangle([164 * S, 0, w * S, h * S], fill=(255, 255, 255))
        done(im, w, h, name)
    # NSIS header (top right of the inner pages) and WiX banner (right end of the top strip).
    for name, w, h in [("nsis-header.bmp", 150, 57), ("wix-banner.bmp", 493, 58)]:
        im = canvas(w, h, (255, 255, 255))
        d = ImageDraw.Draw(im)
        rings(d, w, h, w - 28, h / 2, 4, 4, 7, 12, 1, (217, 240, 238))
        ic = icon.resize((40 * S, 40 * S), Image.LANCZOS)
        im.paste(ic, ((w - 48) * S, int((h - 40) / 2 * S)), ic)
        done(im, w, h, name)


dmg()
windows()
