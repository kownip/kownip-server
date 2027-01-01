#!/usr/bin/env python3
"""Build the chosen kownip name (wordmark), mark and lockup as separate files.

Run: python3 design/branding/build_name.py
Output: design/branding/drafts/design-list-4/{mark,wordmark,lockup}/

The name is Open Sauce Sans Bold. The k is the plain letter (only nav redraws it), and two letters change:
  o  filled in: a solid disc
  i  a bar with a moss dot (the dot glows on dark grounds)

Versions:
  Where each is used: nav = the kow nav bar, app = the kow sign-in page (with the mark),
  a / light = large marketing files, and the GitHub page.
  a      dark grounds. White letters, a glass i with a glowing moss dot.
  app    the kow sign-in page. Plain letters, a solid white o, a moss dot on a white i, a period at the end.
  nav    the nav bar. k drawn as the mark with a grey bar, solid white o, white i with a plain moss dot, a period.
  light  light grounds. Charcoal letters and bars. Only the mark's bar has the lit edge.
"""
import os

from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.recordingPen import DecomposingRecordingPen
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont

import build as kit

OUT = os.path.join(kit.HERE, "drafts/design-list-4")


def accent():
    """(stops on dark, stops on light) for kit.COLOUR, always three stops. Read at call time, so
    build_colours.py can change kit.COLOUR between builds."""
    dark, light = kit.COLOURS[kit.COLOUR]
    return (dark if len(dark) == 3 else dark * 3), (light if len(light) == 3 else light * 3)
INK, WHITE, PAPER = "#292929", "#ffffff", kit.PAPER   # INK matches the bar colour

XH = 31.0          # x-height of the name, in mark units (the mark is 85.5 tall)
GAP = 24           # space between mark and name in a lockup
PAD = 20           # clear space around every file

font = TTFont(kit.FONT)
glyphs, cmap = font.getGlyphSet(), font.getBestCmap()
S = XH / font["OS/2"].sxHeight
TRACK = kit.TRACKING * S * font["head"].unitsPerEm

EDGE = kit.EDGE


def halo():
    b = accent()[0][1]
    return (f'<radialGradient id="halo"><stop offset="0" stop-color="{b}" stop-opacity=".55"/>'
            f'<stop offset="1" stop-color="{b}" stop-opacity="0"/></radialGradient>')


def contours(ch, x):
    """Each contour of a letter as (path d, bounds), placed at x on the baseline."""
    rec = DecomposingRecordingPen(glyphs)
    glyphs[cmap[ord(ch)]].draw(rec)
    out, cur = [], []
    for op, args in rec.value:
        cur.append((op, args))
        if op in ("closePath", "endPath"):
            pen, bounds = SVGPathPen(glyphs, lambda v: f"{v:.2f}".rstrip("0").rstrip(".")), BoundsPen(glyphs)
            for p in (TransformPen(pen, (S, 0, 0, -S, x, 0)), TransformPen(bounds, (S, 0, 0, -S, x, 0))):
                for o, a in cur:
                    getattr(p, o)(*a)
            out.append((pen.getCommands(), bounds.bounds))
            cur = []
    return out


ASC = -contours("k", 0)[0][1][1]                                   # height of the k
_i = contours("i", 0)
STEM = max(_i, key=lambda c: c[1][3])[1]
SW = STEM[2] - STEM[0]                                             # stem width


class Ids:
    """Unique ids inside one file."""
    def __init__(self):
        self.n, self.defs = 0, ""

    def gradient(self, box, stops):
        self.n += 1
        gid = f"g{self.n}"
        self.defs += (f'<linearGradient id="{gid}" gradientUnits="userSpaceOnUse" x1="{box[0]:.2f}" y1="{box[1]:.2f}" '
                      f'x2="{box[2]:.2f}" y2="{box[3]:.2f}">' + "".join(
                          f'<stop offset="{o}" stop-color="{c}"/>' for o, c in zip((0, .5, 1), stops if len(stops) == 3 else stops * 3))
                      + "</linearGradient>")
        return f"url(#{gid})"

    def need(self, text):
        if text not in self.defs:
            self.defs += text


def bar(ids, x, y, w, h, light):
    if light:   # plain, the same colour as the letters. Only the mark's bar has the lit edge.
        return f'<rect x="{x:.2f}" y="{y:.2f}" width="{w:.2f}" height="{h:.2f}" rx="{w / 2:.2f}" fill="{INK}"/>'
    ids.need(EDGE)
    return (f'<rect x="{x:.2f}" y="{y:.2f}" width="{w:.2f}" height="{h:.2f}" rx="{w / 2:.2f}" '
            'fill="#fff" fill-opacity=".16" stroke="url(#edge)" stroke-width="1"/>')


def name(version, ids):
    """Return (svg shapes, width). The baseline is y=0, letters go up (negative y)."""
    light = version == "light"
    ink = INK if light else WHITE
    moss = accent()[1] if light else accent()[0]

    if version != "nav":   # k: the plain letter
        out = f'<path d="{"".join(c[0] for c in contours("k", 0))}" fill="{ink}"/>'
        x = glyphs[cmap[ord("k")]].width * S + TRACK
        return _rest(version, ids, out, x, light, ink, moss)

    # nav only. k: bar, then a chevron as tall as the small letters
    st = SW * 1.12
    half = (XH - st) / 2
    vx, cy = SW + st * .28 + st / 2, -XH / 2
    # grey bar: the solid mark's bar (white at 60%), it shows better than glass at nav size
    out = f'<rect x="0" y="{-ASC:.2f}" width="{SW:.2f}" height="{ASC:.2f}" rx="{SW / 2:.2f}" fill="#fff" fill-opacity=".6"/>'
    out += (f'<path d="M{vx + half:.2f} {cy - half:.2f}L{vx:.2f} {cy:.2f}L{vx + half:.2f} {cy + half:.2f}" fill="none" '
            f'stroke="{ids.gradient((vx, cy - half - st / 2, vx + half + st / 2, cy + half + st / 2), moss)}" '
            f'stroke-width="{st:.2f}" stroke-linecap="round" stroke-linejoin="round"/>')
    x = vx + half + st / 2 + 1.5
    return _rest(version, ids, out, x, light, ink, moss)


def _rest(version, ids, out, x, light, ink, moss):
    """The letters after the k."""
    for ch in "ownip." if version in ("app", "nav") else "ownip":
        cs = contours(ch, x)
        if ch == "o":   # filled in: the outer contour only, no counter
            outer = max(cs, key=lambda c: (c[1][2] - c[1][0]) * (c[1][3] - c[1][1]))
            out += f'<path d="{outer[0]}" fill="{ink}"/>'
        elif ch == "i":
            dot = min(cs, key=lambda c: c[1][1])
            stem = [c for c in cs if c is not dot][0][1]
            db = dot[1]
            if version in ("app", "nav"):   # plain white stem
                out += f'<path d="{[c for c in cs if c is not dot][0][0]}" fill="{ink}"/>'
            else:
                out += bar(ids, stem[0], stem[1], stem[2] - stem[0], stem[3] - stem[1], light)
            if not light and version not in ("app", "nav"):   # the glow
                ids.need(halo())
                out += f'<circle cx="{(db[0] + db[2]) / 2:.2f}" cy="{(db[1] + db[3]) / 2:.2f}" r="{(db[2] - db[0]) * 1.5:.2f}" fill="url(#halo)"/>'
            out += f'<path d="{dot[0]}" fill="{ids.gradient(db, moss)}"/>'
        else:
            out += f'<path d="{"".join(c[0] for c in cs)}" fill="{ink}"/>'
        x += glyphs[cmap[ord(ch)]].width * S + TRACK
    return out, x - TRACK


def light_bar(ids):
    """The dark version's bar, made opaque: 16% white on black is #292929. Same lit edge."""
    ids.need(EDGE)
    return '<rect x="80" y="18" width="16" height="84" rx="8" fill="#292929" stroke="url(#edge)" stroke-width="1.5"/>'


def the_mark(light, ids):
    """The mark in its own 120 box."""
    if not light:
        defs, shapes = kit.mark("glass")
        ids.need(defs)
        return shapes
    return (f'<path d="{kit.CHEVRON}" fill="none" stroke="{ids.gradient(kit.CHEV_BOX, accent()[1])}" stroke-width="18" '
            f'stroke-linecap="round" stroke-linejoin="round"/>' + light_bar(ids))


def save(rel, w, h, ids, body, ground):
    text = kit.svg(round(w, 2), round(h, 2), ids.defs, body)
    path = os.path.join(OUT, rel + ".svg")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(text)
    # PNG previews: one with no ground, one on the ground it is made for.
    px = 1200 if w > h else 600
    kit.raster(text, px, round(px * h / w)).save(os.path.join(OUT, rel + ".png"))
    flat = kit.svg(round(w, 2), round(h, 2), ids.defs, f'<rect width="{w:.2f}" height="{h:.2f}" fill="{ground}"/>' + body)
    kit.raster(flat, px, round(px * h / w)).convert("RGB").save(os.path.join(OUT, rel + "-preview.png"))


VERSIONS = ("a", "nav", "app", "light")
# Optical fix for the lockups: centred on its x-height, the name looks high next to the mark,
# so it sits DROP mark units lower (about 2px at 44px tall).
DROP = 4


def kit_wordmark(version, ground=None):
    """The name alone, with clear space."""
    ids = Ids()
    shapes, tw = name(version, ids)
    top, bottom = ASC + PAD, XH * .42 + PAD
    w, h = tw + 2 * PAD, top + bottom
    body = (f'<rect width="{w:.2f}" height="{h:.2f}" fill="{ground}"/>' if ground else "")
    body += f'<g transform="translate({PAD} {top:.2f})">{shapes}</g>'
    return kit.svg(round(w, 2), round(h, 2), ids.defs, body), w, h


def kit_lockup(version, stacked=False, ground=None, k=1.0, canvas=None):
    """A lockup for kit/: mark plus name. `k` scales everything; `canvas` (w, h) centres it on that size."""
    light = version == "light"
    ids = Ids()
    m = the_mark(light, ids)
    shapes, tw = name(version, ids)
    if stacked:
        w, h = max(kit.MARK_W, tw) + 2 * PAD, PAD + kit.MARK_H + 22 + ASC + XH * .42 + PAD
        parts = (f'<g transform="translate({w / 2 - kit.MARK_CX:.2f} {PAD - kit.MARK_Y:.2f})">{m}</g>'
                 f'<g transform="translate({(w - tw) / 2:.2f} {PAD + kit.MARK_H + 22 + ASC:.2f})">{shapes}</g>')
    else:
        w, h = PAD + kit.MARK_W + GAP + tw + PAD, kit.MARK_H + 2 * PAD
        parts = (f'<g transform="translate({PAD - kit.MARK_X} {PAD - kit.MARK_Y})">{m}</g>'
                 f'<g transform="translate({PAD + kit.MARK_W + GAP:.2f} {h / 2 + XH / 2 + DROP:.2f})">{shapes}</g>')
    if canvas:
        cw, ch = canvas
        parts = f'<g transform="translate({(cw - w * k) / 2:.2f} {(ch - h * k) / 2:.2f}) scale({k})">{parts}</g>'
        w, h = cw, ch
    if ground:
        parts = f'<rect width="{w:.2f}" height="{h:.2f}" fill="{ground}"/>' + parts
    return kit.svg(round(w, 2), round(h, 2), ids.defs, parts), w, h


def build_kit():
    """Lockups, link preview and TV banner in kit/, with the custom name."""
    for sub in ("lockup", "wordmark"):
        d = os.path.join(kit.KIT, sub)
        for f in os.listdir(d) if os.path.isdir(d) else []:
            os.remove(os.path.join(d, f))
    for fname, version, stacked in [("kownip-horizontal", "a", False), ("kownip-horizontal-light", "light", False),
                                    ("kownip-stacked", "a", True), ("kownip-stacked-light", "light", True),
                                    ("kownip-horizontal-app", "app", False)]:
        text, w, h = kit_lockup(version, stacked)
        kit.write(f"lockup/{fname}.svg", text)
        flat, _, _ = kit_lockup(version, stacked, PAPER if version == "light" else kit.BLACK)
        kit.png("lockup", flat, [(f"{fname}.png", 1200)], base=1200, opaque=True, aspect=w / h)
    for version in VERSIONS:
        text, w, h = kit_wordmark(version)
        kit.write(f"wordmark/kownip-wordmark-{version}.svg", text)
        flat, _, _ = kit_wordmark(version, PAPER if version == "light" else kit.BLACK)
        kit.png("wordmark", flat, [(f"kownip-wordmark-{version}.png", 1200)], base=1200, opaque=True, aspect=w / h)
    for rel, (cw, ch), mark_h, files in [("web", (1200, 630), 150, [("og-image.png", 1200)]),
                                         ("tv", (1280, 720), 190, [("banner-1280x720.png", 1280), ("banner-320x180.png", 320)])]:
        text, _, _ = kit_lockup("a", False, kit.BLACK, k=mark_h / kit.MARK_H, canvas=(cw, ch))
        kit.png(rel, text, files, base=cw, opaque=True, aspect=cw / ch)


def main():
    for label, light in (("dark", False), ("light", True)):
        ids = Ids()
        shapes = the_mark(light, ids)
        w, h = kit.MARK_W + 2 * PAD, kit.MARK_H + 2 * PAD
        save(f"mark/kownip-mark-{label}", w, h, ids, f'<g transform="translate({PAD - kit.MARK_X} {PAD - kit.MARK_Y})">{shapes}</g>',
             PAPER if light else kit.BLACK)

    for version in VERSIONS:
        light = version == "light"
        ground = PAPER if light else kit.BLACK

        ids = Ids()
        shapes, tw = name(version, ids)
        top, bottom = ASC + PAD, XH * .42 + PAD
        save(f"wordmark/kownip-wordmark-{version}", tw + 2 * PAD, top + bottom, ids,
             f'<g transform="translate({PAD} {top:.2f})">{shapes}</g>', ground)

        ids = Ids()
        m = the_mark(light, ids)
        shapes, tw = name(version, ids)
        w, h = PAD + kit.MARK_W + GAP + tw + PAD, kit.MARK_H + 2 * PAD
        body = (f'<g transform="translate({PAD - kit.MARK_X} {PAD - kit.MARK_Y})">{m}</g>'
                f'<g transform="translate({PAD + kit.MARK_W + GAP:.2f} {h / 2 + XH / 2:.2f})">{shapes}</g>')
        save(f"lockup/kownip-lockup-{version}", w, h, ids, body, ground)
    build_kit()
    print("built", OUT)


if __name__ == "__main__":
    main()
