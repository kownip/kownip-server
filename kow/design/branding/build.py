#!/usr/bin/env python3
"""Build the kownip branding kit from the mark geometry.

Run from anywhere: python3 design/branding/build.py
Needs: fontTools, brotli, Pillow, and Google Chrome (used to turn SVG into PNG).
Output goes to design/branding/kit/. Change COLOUR to rebuild in another colour.
"""
import os
import subprocess
import tempfile
import time

from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
KIT = os.path.join(HERE, "kit")
# The typeface for the name. Open Sauce Sans is under the SIL Open Font License
# (fonts/OFL.txt). WEIGHT is used only when the file is a variable font.
FONT = os.path.join(HERE, "fonts/OpenSauceSans-Bold.ttf")
WEIGHT = 700
TRACKING = -0.02
# Sizes below are written for Inter. Other fonts are scaled to the same x-height.
REF_XHEIGHT = 1118 / 2048
CHROME = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"

# Chevron colour: three gradient stops, or one flat colour. "dark" is the
# version for light grounds.
COLOURS = {
    "moss-gradient": (["#d6f58a", "#9fd35c", "#1e9a96"], ["#8fca3c", "#55a83a", "#0f7f7b"]),
    "moss-flat": (["#9fd35c"], ["#55a83a"]),
    "white": (["#ffffff"], ["#111111"]),
    "ocean": (["#8fe6dc", "#5fb7e8", "#3a62d6"], ["#3fb9ad", "#2f8fd0", "#2747b8"]),
    "nebula": (["#dccbff", "#b79cf2", "#d24bb0"], ["#9a7be6", "#8a5fe0", "#b02f92"]),
    "canyon": (["#f8dc8a", "#f0b44c", "#d74632"], ["#e0a52c", "#dd8a1e", "#c03a28"]),
    "blossom": (["#ffc4a2", "#f08fb0", "#9a3ea0"], ["#f08a5c", "#dd5f8c", "#8a2f90"]),
    "coral": (["#ff8a6b", "#ff5a4d", "#e02f4f"], ["#f0603c", "#e8402f", "#c8203f"]),
}
COLOUR = "moss-gradient"

BLACK = "#000000"
PAPER = "#f3f5ef"

# The mark, on a 0 0 120 120 box. The bar is fixed at x 80..96. The chevron sits CHEV_SHIFT units
# left of where it was first drawn, so there is a clear gap between them.
CHEV_SHIFT = 5
CHEVRON = f"M{36.75 - CHEV_SHIFT} 28.25L{68.5 - CHEV_SHIFT} 60L{36.75 - CHEV_SHIFT} 91.75"
MARK_X, MARK_Y = 27.75 - CHEV_SHIFT, 17.25          # top left of the ink (x runs to 96.75, y to 102.75)
MARK_W, MARK_H = 96.75 - MARK_X, 85.5
MARK_CX, MARK_CY = MARK_X + MARK_W / 2, 60.0
CHEV_BOX = (24 - CHEV_SHIFT, 18, 78 - CHEV_SHIFT, 102)   # the chevron gradient runs corner to corner

EDGE = ('<linearGradient id="edge" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fff" stop-opacity=".75"/>'
        '<stop offset=".5" stop-color="#fff" stop-opacity=".1"/><stop offset="1" stop-color="#fff" stop-opacity=".2"/></linearGradient>')


def gradient(gid, stops):
    if len(stops) == 1:
        return "", stops[0]
    g = (f'<linearGradient id="{gid}" gradientUnits="userSpaceOnUse" x1="{CHEV_BOX[0]}" y1="18" x2="{CHEV_BOX[2]}" y2="102">'
         f'<stop offset="0" stop-color="{stops[0]}"/><stop offset=".5" stop-color="{stops[1]}"/>'
         f'<stop offset="1" stop-color="{stops[2]}"/></linearGradient>')
    return g, f"url(#{gid})"


def mark(variant):
    """Return (defs, shapes) for one mark variant, in the 120 box."""
    on_dark, on_light = COLOURS[COLOUR]
    defs = ""
    bar = '<rect x="80" y="18" width="16" height="84" rx="8" {}/>'
    if variant == "glass":      # full mark, dark grounds, 32px and larger
        defs, stroke = gradient("chev", on_dark)
        defs += EDGE
        b = bar.format('fill="#fff" fill-opacity=".16" stroke="url(#edge)" stroke-width="1.5"')
    elif variant == "solid":    # dark grounds, smaller than 32px
        defs, stroke = gradient("chev", on_dark)
        b = bar.format('fill="#fff" fill-opacity=".6"')
    elif variant == "light":    # light grounds
        defs, stroke = gradient("chevd", on_light)
        b = bar.format('fill="#000" fill-opacity=".12" stroke="#000" stroke-opacity=".28" stroke-width="1.5"')
    elif variant == "white":    # one colour on dark
        stroke, b = "#fff", bar.format('fill="#fff" fill-opacity=".45"')
    elif variant == "black":    # one colour on light
        stroke, b = "#000", bar.format('fill="#000" fill-opacity=".38"')
    else:
        raise ValueError(variant)
    chev = (f'<path d="{CHEVRON}" fill="none" stroke="{stroke}" stroke-width="18" '
            'stroke-linecap="round" stroke-linejoin="round"/>')
    return defs, chev + b


def placed(variant, k, cx, cy):
    """The mark scaled by k with its ink centred on (cx, cy)."""
    defs, shapes = mark(variant)
    return defs, f'<g transform="translate({cx - MARK_CX * k:.3f} {cy - MARK_CY * k:.3f}) scale({k})">{shapes}</g>'


def svg(w, h, defs, body, title="kownip"):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w:g} {h:g}" role="img" aria-label="kownip">\n'
            f'  <title>{title}</title>\n  <defs>{defs}</defs>\n  {body}\n</svg>\n')


# --- wordmark: "kownip" as outlines -----------------------------
_font = None


def wordmark(size, tracking=TRACKING):
    """Return (path d, width, x-height) for "kownip" at the given font size."""
    global _font
    if _font is None:
        _font = TTFont(FONT)
        if "fvar" in _font:
            _font = instantiateVariableFont(_font, {"wght": WEIGHT})
    gs, cmap = _font.getGlyphSet(), _font.getBestCmap()
    upm = _font["head"].unitsPerEm
    size = size * REF_XHEIGHT / (_font["OS/2"].sxHeight / upm)
    s = size / upm
    x, parts = 0.0, []
    for i, ch in enumerate("kownip"):
        name = cmap[ord(ch)]
        pen = SVGPathPen(gs, lambda v: f"{v:.2f}".rstrip("0").rstrip("."))
        gs[name].draw(TransformPen(pen, (s, 0, 0, -s, x, 0)))
        parts.append(pen.getCommands())
        x += gs[name].width * s + (tracking * size if i < 5 else 0)
    return "".join(parts), x, _font["OS/2"].sxHeight * s


def lockup(variant, text_fill, stacked=False, ground=None, pad=20):
    mdefs, mshapes = mark(variant)
    if stacked:
        size = 40
        d, tw, xh = wordmark(size)
        w = max(MARK_W, tw) + 2 * pad
        mark_top = pad
        base = mark_top + MARK_H + 14 + size * 0.74
        h = base + size * 0.2 + pad
        mx = w / 2 - MARK_CX
        my = mark_top - 17.25
        tx = (w - tw) / 2
    else:
        size = 56
        d, tw, xh = wordmark(size)
        gap = 22
        w = pad + MARK_W + gap + tw + pad
        h = MARK_H + 2 * pad
        mx, my = pad - MARK_X, pad - MARK_Y
        tx = pad + MARK_W + gap
        base = h / 2 + xh / 2
    body = ""
    if ground:
        body += f'<rect width="{w:.2f}" height="{h:.2f}" fill="{ground}"/>'
    body += f'<g transform="translate({mx:.2f} {my:.2f})">{mshapes}</g>'
    body += f'<path transform="translate({tx:.2f} {base:.2f})" fill="{text_fill}" d="{d}"/>'
    return svg(round(w, 2), round(h, 2), mdefs, body), w, h


def tile(variant, k, ground=None, rx=0, size=120):
    """A square icon: optional ground, mark at scale k in the centre."""
    defs, m = placed(variant, k, 60, 60)
    body = (f'<rect width="120" height="120" rx="{rx}" fill="{ground}"/>' if ground else "") + m
    return svg(120, 120, defs, body)


def banner(w, h, mark_h):
    """Horizontal lockup centred on a black ground."""
    k = mark_h / MARK_H
    size = 56 * k
    d, tw, xh = wordmark(size)
    gap = 22 * k
    total = MARK_W * k + gap + tw
    x0 = (w - total) / 2
    defs, m = placed("glass", k, x0 + MARK_W * k / 2, h / 2)
    body = (f'<rect width="{w}" height="{h}" fill="{BLACK}"/>{m}'
            f'<path transform="translate({x0 + MARK_W * k + gap:.2f} {h / 2 + xh / 2:.2f})" fill="#fff" d="{d}"/>')
    return svg(w, h, defs, body)


# --- output -------------------------------------------------------------------
def write(rel, text):
    path = os.path.join(KIT, rel)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(text)
    return path


def raster(svg_text, w, h):
    """Render SVG text with Chrome at w x h and return an RGBA image."""
    with tempfile.TemporaryDirectory() as tmp:
        page, out = os.path.join(tmp, "p.html"), os.path.join(tmp, "p.png")
        body = svg_text.replace("<svg ", f'<svg width="{w}" height="{h}" style="display:block" ', 1)
        with open(page, "w") as f:
            f.write(f'<!doctype html><html><body style="margin:0;background:transparent">{body}</body></html>')
        cmd = [CHROME, "--headless=new", "--disable-gpu", "--hide-scrollbars",
               "--default-background-color=00000000", "--force-device-scale-factor=1",
               f"--window-size={w},{h}", f"--screenshot={out}", f"file://{page}"]
        for attempt in range(4):   # headless Chrome sometimes exits with an error. Try again.
            if subprocess.run(cmd, capture_output=True).returncode == 0:
                break
            time.sleep(2)
        else:
            subprocess.run(cmd, check=True, capture_output=True)
        im = Image.open(out).convert("RGBA")
        im.load()
    if im.size != (w, h):
        raise RuntimeError(f"Chrome made {im.size}, wanted {(w, h)}")
    return im


def png(rel, svg_text, sizes, base=1024, opaque=False, aspect=1.0):
    """Render once at `base`, then write one PNG per (name, width)."""
    big = raster(svg_text, base, round(base / aspect))
    for name, width in sizes:
        im = big if width == base else big.resize((width, round(width / aspect)), Image.LANCZOS)
        if opaque:
            im = im.convert("RGB")
        path = os.path.join(KIT, rel, name)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        im.save(path, optimize=True)
    return big


def main():
    # 1. Mark on its own, no ground.
    for v, name in [("glass", "kownip-mark"), ("solid", "kownip-mark-small"), ("light", "kownip-mark-light"),
                    ("white", "kownip-mark-white"), ("black", "kownip-mark-black")]:
        write(f"mark/{name}.svg", tile(v, 1))

    # 2. Lockups, link preview and TV banner carry the name: build_name.build_kit() draws them (step 7).

    # 3. Web: tab icon, home-screen icons, link preview.
    fav = tile("solid", 0.86, BLACK, rx=27)
    write("web/favicon.svg", fav)
    big = png("web", fav, [("favicon-16.png", 16), ("favicon-32.png", 32), ("favicon-48.png", 48)])
    big.save(os.path.join(KIT, "web/favicon.ico"), sizes=[(16, 16), (32, 32), (48, 48)])
    write("web/mask-icon.svg", tile("black", 1.2))
    png("web", tile("glass", 0.86, BLACK), [("apple-touch-icon.png", 180), ("icon-192.png", 192), ("icon-512.png", 512)], opaque=True)
    png("web", tile("glass", 0.62, BLACK), [("icon-maskable-512.png", 512)], opaque=True)

    # 4. Apple: one 1024 image per appearance (default, dark, tinted).
    for name, text, opaque in [
        ("icon-default", tile("glass", 0.7, BLACK), True),
        ("icon-dark", tile("glass", 0.7), False),
        ("icon-tinted", tile("white", 0.7, BLACK), True),
        ("icon-light-alt", tile("light", 0.7, PAPER), True),
    ]:
        write(f"apple/{name}.svg", text)
        png("apple", text, [(f"{name}-1024.png", 1024)], opaque=opaque)

    # 5. Android: adaptive layers (108dp box, 66dp safe circle), plus the store icon.
    for name, text, opaque in [
        ("ic_launcher_foreground", tile("glass", 0.56), False),
        ("ic_launcher_background", svg(120, 120, "", f'<rect width="120" height="120" fill="{BLACK}"/>'), True),
        ("ic_launcher_monochrome", tile("white", 0.56), False),
    ]:
        write(f"android/{name}.svg", text)
        png("android", text, [(f"{name}-432.png", 432)], opaque=opaque)
    png("android", tile("glass", 0.7, BLACK), [("play-store-512.png", 512)], opaque=True)

    # 6. Other places: profile picture, TV home row.
    png("social", tile("glass", 0.98, BLACK), [("avatar-512.png", 512)], opaque=True)

    import build_name   # 7. lockups, og-image, tv banner
    build_name.build_kit()
    print("built", KIT, "in", COLOUR)


if __name__ == "__main__":
    main()
