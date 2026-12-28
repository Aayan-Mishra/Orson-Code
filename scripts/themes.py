#!/usr/bin/env python3
"""Works out the color themes and writes them to ui/src/looks.css.

Every theme has the lightness of Graphite, the one in style.css, and only differs in hue. So they
all read equally well, which this checks: text needs a contrast of 4.5 to 1 on whatever it's on.

  python3 scripts/themes.py          write the file
"""
import math, re, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# Hue of the grays, hue and strength of the buttons, then keywords, strings, functions and types.
LOOKS = {
    "midnight": (264, 262, .085, (305, 78, 245, 190)),
    "pine": (165, 162, .075, (335, 95, 215, 158)),
    "ember": (68, 62, .08, (18, 88, 235, 145)),
    "dusk": (305, 308, .08, (345, 65, 280, 200)),
}
NEEDS = 4.5

def color(l, c, h):
    """OKLCH to #RRGGBB, with less color if the screen can't show that much."""
    while True:
        a, b = c * math.cos(math.radians(h)), c * math.sin(math.radians(h))
        x, y, z = (l + .3963377774 * a + .2158037573 * b) ** 3, (l - .1055613458 * a - .0638541728 * b) ** 3, (l - .0894841775 * a - 1.2914855480 * b) ** 3
        rgb = [4.0767416621 * x - 3.3077115913 * y + .2309699292 * z, -1.2684380046 * x + 2.6097574011 * y - .3413193965 * z, -.0041960863 * x - .7034186147 * y + 1.7076147010 * z]
        if all(-.0005 <= v <= 1.0005 for v in rgb) or c < .001: break
        c -= .002
    f = lambda v: 12.92 * v if v <= .0031308 else 1.055 * v ** (1 / 2.4) - .055
    return "#" + "".join(f"{round(f(min(1, max(0, v))) * 255):02X}" for v in rgb)
def parts(c):
    if c[0] == "#":
        c = c[1:] if len(c) == 7 else "".join(x * 2 for x in c[1:])
        return [int(c[i:i + 2], 16) for i in (0, 2, 4)] + [1.0]
    return [float(x) for x in re.findall(r"[\d.]+", c)]
def over(top, below):
    t, b = parts(top), parts(below)
    return "#" + "".join(f"{round(t[i] * t[3] + b[i] * (1 - t[3])):02X}" for i in range(3))
def contrast(a, b):
    lin = lambda v: v / 12.92 if v <= .04045 else ((v + .055) / 1.055) ** 2.4
    x, y = sorted((sum(w * lin(v / 255) for w, v in zip((.2126, .7152, .0722), parts(c))) for c in (a, b)), reverse=True)
    return (x + .05) / (y + .05)
def clear(c, alpha): r = parts(c); return f"rgba({int(r[0])},{int(r[1])},{int(r[2])},{alpha:g})"

def dark(h, accent, strength, code):
    tint = color(.93, .03, h)
    pop = color(.25, .022, h)
    return {
        "win": color(.148, .016, h), "sheet": color(.19, .018, h), "pop": pop, "glass": clear(color(.255, .022, h), .9),
        "t1": color(.945, .008, h), "t2": color(.75, .02, h), "t3": color(.66, .024, h), "ico": color(.68, .024, h),
        "line": clear(tint, .075), "edge": clear(tint, .16), "hi": clear(tint, .05), "f0": clear(tint, .028), "f1": clear(tint, .052), "f2": clear(tint, .095), "trk": clear(tint, .18),
        "inv": color(.87, strength, accent), "oninv": color(.2, .03, accent),
        "c0": color(.88, .012, h), **{k: color(.79, .1, x) for k, x in zip(("kw", "st", "fn", "ty"), code)}, "cm": color(.63, .028, h),
    }
def light(h, accent, strength, code):
    ink = color(.25, .05, h)
    return {
        "win": color(.945, .0095, h), "sheet": color(.995, .003, h), "pop": color(.998, .002, h), "glass": clear(color(.995, .003, h), .82),
        "t1": color(.225, .02, h), "t2": color(.44, .03, h), "t3": color(.51, .032, h), "ico": color(.515, .032, h),
        "line": clear(ink, .085), "edge": clear(ink, .19), "hi": "rgba(255,255,255,.9)", "f0": clear(ink, .022), "f1": clear(ink, .042), "f2": clear(ink, .082), "trk": clear(ink, .2),
        "inv": color(.37, strength * 1.05, accent), "oninv": "#FFFFFF",
        "c0": color(.29, .018, h), **{k: color(.47, .13, x) for k, x in zip(("kw", "st", "fn", "ty"), code)}, "cm": color(.52, .03, h),
    }
# As far apart as they go, for tired eyes and bright rooms.
CONTRAST = ({
    "win": "#000000", "sheet": "#000000", "pop": "#0C0C0C", "glass": "rgba(12,12,12,.94)", "t1": "#FFFFFF", "t2": "#DADADA", "t3": "#BDBDBD", "ico": "#CFCFCF",
    "line": "rgba(255,255,255,.26)", "edge": "rgba(255,255,255,.42)", "hi": "rgba(255,255,255,0)", "f0": "rgba(255,255,255,0)", "f1": "rgba(255,255,255,.09)", "f2": "rgba(255,255,255,.18)", "trk": "rgba(255,255,255,.45)",
    "inv": "#FFFFFF", "oninv": "#000000", "live": "#FFC14D", "ok": "#5FE3A1", "no": "#FF8A80", "c0": "#FFFFFF", "kw": "#D9BFFF", "st": "#FFD08A", "fn": "#9CCBFF", "ty": "#8BEBDD", "cm": "#BDBDBD",
}, {
    "win": "#FFFFFF", "sheet": "#FFFFFF", "pop": "#FFFFFF", "glass": "rgba(255,255,255,.96)", "t1": "#000000", "t2": "#2E2E2E", "t3": "#454545", "ico": "#333333",
    "line": "rgba(0,0,0,.3)", "edge": "rgba(0,0,0,.5)", "hi": "rgba(255,255,255,0)", "f0": "rgba(0,0,0,0)", "f1": "rgba(0,0,0,.055)", "f2": "rgba(0,0,0,.11)", "trk": "rgba(0,0,0,.5)",
    "inv": "#000000", "oninv": "#FFFFFF", "live": "#7A4300", "ok": "#005E33", "no": "#A31208", "c0": "#000000", "kw": "#5A1FA8", "st": "#713400", "fn": "#003F94", "ty": "#00504A", "cm": "#454545",
})

def base():
    """Graphite, from style.css: what a theme doesn't change."""
    css = (ROOT / "ui/src/style.css").read_text()
    blocks = [re.search(p + r"\s*\{(.*?)\n\}", css, re.S)[1] for p in (r":root, \[data-look\]", r"\[data-theme=light\]")]
    d, l = [dict(re.findall(r"--(\w+): ([^;]+);", b)) for b in blocks]
    return d, {**d, **l}
def check(name, c):
    bad, sheet = [], c["sheet"]
    chosen = over(c["f2"], sheet)
    pairs = [(t, on) for t in ("t1", "t2", "t3") for on in (c["win"], sheet, c["pop"], over(c["f0"], sheet), over(c["f1"], sheet))] + [("t1", chosen), ("t2", chosen), ("oninv", c["inv"])]
    pairs += [(t, on) for t in ("live", "ok", "no") for on in (sheet, c["pop"])]
    pairs += [(t, on) for t in ("c0", "kw", "st", "fn", "ty", "cm") for on in (sheet, over(c["addl"], sheet), over(c["dell"], sheet))]
    worst = 99
    for t, on in pairs:
        r = contrast(c[t], on); worst = min(worst, r)
        if r < NEEDS: bad.append(f"  {name}: {t} {c[t]} on {on} is {r:.2f}")
    print(f"{name:<16} lowest contrast {worst:.2f}")
    return bad

looks = {"graphite": ({}, {}), **{k: (dark(*v), light(*v)) for k, v in LOOKS.items()}, "contrast": CONTRAST}
bases, bad = base(), []
for name, pair in looks.items():
    for kind, b, c in zip(("dark", "light"), bases, pair): bad += check(f"{name} {kind}", {**b, **c})
if bad: sys.exit("Too faint:\n" + "\n".join(bad))

out = ["/* Written by scripts/themes.py. Change that instead. */"]
for name, (d, l) in looks.items():
    assert set(d) == set(l), name
    if not d: continue
    say = lambda c: " ".join(f"--{k}: {v};" for k, v in c.items())
    out += [f"[data-look={name}] {{ {say(d)} }}", f"[data-look={name}][data-theme=light] {{ {say(l)} }}"]
(ROOT / "ui/src/looks.css").write_text("\n".join(out) + "\n")

# The window has its color before the page does.
rust = (ROOT / "app/src/main.rs").read_text()
rows = [f"        Look::{n.capitalize()} => ({', '.join('0x' + v['win'][1:].lower() for v in ({**bases[0], **d}, {**bases[1], **l}))})," for n, (d, l) in looks.items()]
start, end = "        // From scripts/themes.py.\n", "\n    }"
i = rust.index(start) + len(start); j = rust.index(end, i)
if (new := rust[:i] + "\n".join(rows) + rust[j:]) != rust: (ROOT / "app/src/main.rs").write_text(new)

# The swatches on the home page, which is in a repository of its own.
if not (ROOT / "site").exists(): raise SystemExit
site = (ROOT / "site/components/themes.tsx").read_text()
rows = ["  " + repr([n, n.capitalize(), *({**bases[0], **d}[k].lower() for k in ("win", "pop", "inv"))]).replace("'", '"') + "," for n, (d, _) in looks.items()]
start, end = "const LOOKS = [\n", "\n] as const;"
i = site.index(start) + len(start); j = site.index(end, i)
(ROOT / "site/components/themes.tsx").write_text(site[:i] + "\n".join(rows) + site[j:])
