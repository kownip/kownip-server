#!/usr/bin/env python3
"""Build every branding version in every candidate colour, to compare them side by side.

Run: python3 design/branding/build_colours.py
Output: design/branding/colours/<colour>/*.svg and colours/index.html (open it in a browser).

SVG only: PNGs are made by build.py once a colour is chosen.
"""
import html
import os

import build as kit
import build_name as bn

OUT = os.path.join(kit.HERE, "colours")

# (file, label, ground, make) — ground is the colour the file is shown on in the overview.
ASSETS = [
    ("mark-dark", "Mark, dark", kit.BLACK, lambda: kit.tile("glass", 1)),
    ("mark-light", "Mark, light", kit.PAPER, lambda: kit.tile("light", 1)),
    ("app-icon", "App icon", None, lambda: kit.tile("glass", 0.7, kit.BLACK, rx=27)),
    ("app-icon-light", "App icon, light", None, lambda: kit.tile("light", 0.7, kit.PAPER, rx=27)),
    ("favicon", "Tab icon", None, lambda: kit.tile("solid", 0.86, kit.BLACK, rx=27)),
    ("wordmark-nav", "Nav bar name", kit.BLACK, lambda: bn.kit_wordmark("nav")[0]),
    ("lockup-app", "Sign-in logo", kit.BLACK, lambda: bn.kit_lockup("app")[0]),
    ("lockup-a", "Lockup, dark", kit.BLACK, lambda: bn.kit_lockup("a")[0]),
    ("lockup-light", "Lockup, light", kit.PAPER, lambda: bn.kit_lockup("light")[0]),
    ("stacked", "Stacked", kit.BLACK, lambda: bn.kit_lockup("a", stacked=True)[0]),
]


def main():
    chosen = kit.COLOUR
    try:
        for colour in kit.COLOURS:
            kit.COLOUR = colour
            d = os.path.join(OUT, colour)
            os.makedirs(d, exist_ok=True)
            for name, _, _, make in ASSETS:
                with open(os.path.join(d, f"kownip-{name}.svg"), "w") as f:
                    f.write(make())
    finally:
        kit.COLOUR = chosen

    head = "".join(f"<th>{html.escape(c)}{' (current)' if c == chosen else ''}</th>" for c in kit.COLOURS)
    rows = ""
    for name, label, ground, _ in ASSETS:
        cells = "".join(
            f'<td style="background:{ground or "transparent"}"><img src="{c}/kownip-{name}.svg" alt="{html.escape(label)}, {c}"></td>'
            for c in kit.COLOURS)
        rows += f'<tr class="{"icon" if ground is None else "wide" if name.startswith(("lockup", "wordmark")) else "sq"}"><th>{label}</th>{cells}</tr>'
    page = f"""<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>kownip branding in every colour</title>
<style>
body {{ margin: 24px; background: #151515; color: #ddd; font: 13px system-ui, sans-serif; }}
table {{ border-collapse: separate; border-spacing: 8px; }}
th {{ font-weight: 600; text-align: left; white-space: nowrap; }}
thead th {{ text-align: center; }}
td {{ border-radius: 12px; padding: 10px; text-align: center; vertical-align: middle; }}
tr.sq img {{ height: 72px; }}
tr.icon img {{ height: 72px; }}
tr.wide img {{ height: 40px; max-width: 200px; }}
</style></head><body>
<h1>kownip branding in every colour</h1>
<p>Built by <code>build_colours.py</code>. The current colour is set by <code>COLOUR</code> in <code>build.py</code>.</p>
<table><thead><tr><th></th>{head}</tr></thead><tbody>{rows}</tbody></table>
</body></html>
"""
    with open(os.path.join(OUT, "index.html"), "w") as f:
        f.write(page)
    print("built", OUT)


if __name__ == "__main__":
    main()
