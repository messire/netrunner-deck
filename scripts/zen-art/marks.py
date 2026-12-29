"""Writes the Zen marks of ZEN-FIX (#31-#36): seals of the views, brush arrows, the tree's
connectors and open outlines, the session-map state marks, the soft edges of messages and
steps, the QuotaBar prints and the ragged sides of a dialog's paper.

    python3 scripts/zen-art/marks.py

Like masks.py: fixed seeds, the same files on every run. Masks are white on transparent (the
alpha is the mask); the two strokes the theme colours per variant go to
src/theme/themes/zen/lines.ts.
"""
import json, math, os, random, re, sys
sys.path.insert(0, os.path.dirname(__file__))
from brush import stroke2, svg2, blob, swap_xy, shift, noise1d, ring, fmt, fmt1

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "../.."))
ASSETS = os.path.join(ROOT, "src/assets/zen")

PAIR = re.compile(r"(-?[\d.]+) (-?[\d.]+)")

def mapxy(paths, fn):
    return [(PAIR.sub(lambda m: "{} {}".format(*map(fmt1, fn(float(m.group(1)), float(m.group(2))))), d), o) for d, o in paths]

def rotate(paths, deg, cx, cy):
    a = math.radians(deg); c, s = math.cos(a), math.sin(a)
    return mapxy(paths, lambda x, y: (cx + (x - cx) * c - (y - cy) * s, cy + (x - cx) * s + (y - cy) * c))

def scale(paths, sx, sy=None):
    sy = sx if sy is None else sy
    return mapxy(paths, lambda x, y: (x * sx, y * sy))

def write(name, body, w, h):
    with open(os.path.join(ASSETS, f"{name}.svg"), "w") as f:
        f.write(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {fmt(w)} {fmt(h)}" preserveAspectRatio="none">{body}</svg>\n')

def group(paths):
    return "".join((f'<path d="{d}" fill-opacity="{fmt(o)}"/>' if o < 0.999 else f'<path d="{d}"/>') for d, o in paths)

def mask_file(name, paths, w, h):
    write(name, f'<g fill="#fff" fill-rule="evenodd">{group(paths)}</g>', w, h)

# ---- shapes ----------------------------------------------------------------------------

def band(seed, cx, cy, r, w, a0, a1, n=64, rough=0.12, taper=0.6, squash=1.0):
    """An arc of a brush ring from angle a0 to a1 (radians): thick in the middle, thinner at its ends."""
    rng = random.Random(seed)
    ro, ri = noise1d(rng, 4, 2.0), noise1d(rng, 4, 2.0)
    thick = noise1d(rng, 3, 1.0)
    out, inn = [], []
    for k in range(n + 1):
        t = k / n
        a = a0 + (a1 - a0) * t
        press = (1 - taper) + taper * math.sin(math.pi * min(1.0, max(0.0, t))) ** 0.5
        hw = w / 2 * press * (1 + 0.15 * thick(t))
        r1 = r + hw + rough * w * ro(t)
        r2 = max(0.2, r - hw + rough * w * ri(t))
        out.append((cx + r1 * math.cos(a), cy + r1 * math.sin(a) * squash))
        inn.append((cx + r2 * math.cos(a), cy + r2 * math.sin(a) * squash))
    return ring(out + inn[::-1])

def disc(seed, cx, cy, r, n=48, rough=0.1, a0=0.0, a1=2 * math.pi, chord=False):
    """A filled blot; with a0..a1 and chord, the part of it on one side of a chord (a half disc)."""
    rng = random.Random(seed)
    rad = noise1d(rng, 4, 2.0)
    pts = []
    for k in range(n + 1):
        t = k / n
        a = a0 + (a1 - a0) * t
        rr = r * (1 + rough * rad(t))
        pts.append((cx + rr * math.cos(a), cy + rr * math.sin(a)))
    if chord:
        # the straight side: a slightly wavering cut back to the start
        x0, y0 = pts[0]; x1, y1 = pts[-1]
        for k in range(1, 8):
            u = k / 8
            pts.append((x1 + (x0 - x1) * u + rough * r * 0.3 * rad(u + 0.37), y1 + (y0 - y1) * u + rough * r * 0.3 * rad(u + 0.71)))
    return ring(pts)

def rough_rect(seed, x0, y0, x1, y1, rough=0.35, n=6):
    """A carved bar: a rectangle whose edges waver a little (a seal is cut by hand)."""
    rng = random.Random(seed)
    pts = []
    def edge(ax, ay, bx, by):
        for k in range(n):
            t = k / n
            pts.append((ax + (bx - ax) * t + rng.uniform(-rough, rough), ay + (by - ay) * t + rng.uniform(-rough, rough)))
    edge(x0, y0, x1, y0); edge(x1, y0, x1, y1); edge(x1, y1, x0, y1); edge(x0, y1, x0, y0)
    return ring(pts)

def stamp_square(seed, s=24, inset=1.2, rough=0.5):
    """A square seal's outline: straight-ish sides, softly rounded corners, ragged ink edge."""
    rng = random.Random(seed)
    nz = noise1d(rng, 5, 3.0)
    pts, n = [], 18
    a, b = inset, s - inset
    corners = [(a, a, b, a), (b, a, b, b), (b, b, a, b), (a, b, a, a)]
    k = 0
    for (x0, y0, x1, y1) in corners:
        for i in range(n):
            t = i / n
            x, y = x0 + (x1 - x0) * t, y0 + (y1 - y0) * t
            # pull the corners in a little
            pull = 0.9 * (1 - math.sin(math.pi * t)) ** 6
            cx, cy = s / 2, s / 2
            x += (cx - x) * pull * 0.08; y += (cy - y) * pull * 0.08
            d = rough * nz(k / (4 * n)); k += 1
            nx, ny = (y1 - y0), -(x1 - x0)
            ln = math.hypot(nx, ny) or 1
            pts.append((x + d * nx / ln, y + d * ny / ln))
    return ring(pts)

def stamp_rect(seed, w, h, inset=0.8, rough=0.4):
    """An oblong seal (a name seal): straight-ish sides, corners pulled in, a ragged ink edge."""
    rng = random.Random(seed)
    nz = noise1d(rng, 7, 3.0)
    pts, n = [], 22
    a, b, c, d = inset, w - inset, inset, h - inset
    sides = [(a, c, b, c), (b, c, b, d), (b, d, a, d), (a, d, a, c)]
    k = 0
    for (x0, y0, x1, y1) in sides:
        for i in range(n):
            t = i / n
            x, y = x0 + (x1 - x0) * t, y0 + (y1 - y0) * t
            pull = (1 - math.sin(math.pi * t)) ** 8
            x += (w / 2 - x) * pull * 0.04; y += (h / 2 - y) * pull * 0.12
            o = rough * nz(k / (4 * n)); k += 1
            nx, ny = (y1 - y0), -(x1 - x0)
            ln = math.hypot(nx, ny) or 1
            pts.append((x + o * nx / ln, y + o * ny / ln))
    return ring(pts)

def stamp_round(seed, s=24, inset=1.2, rough=0.06):
    return disc(seed, s / 2, s / 2, s / 2 - inset, n=56, rough=rough)

def seal(name, seed, round_, carve):
    """A vermilion seal (shu-bun): the stamp in full ink, the glyph carved out of it as paper.
    The carved bars never overlap, so even-odd cuts each one out once."""
    s = 24
    stamp = stamp_round(seed, s) if round_ else stamp_square(seed, s)
    mask_file(name, [(stamp + "".join(carve), 1.0)], s, s)

# ---- seals of the four views (#31) -----------------------------------------------------
R = rough_rect
# DECK, the main view: 田, a field (a frame with a cross)
seal("seal-deck", 211, False, [
    R(1, 5, 5, 19, 6.6), R(2, 5, 17.4, 19, 19), R(3, 5, 6.6, 6.6, 17.4), R(4, 17.4, 6.6, 19, 17.4),
    R(5, 11.2, 6.6, 12.8, 17.4), R(6, 6.6, 11.2, 11.2, 12.8), R(7, 12.8, 11.2, 17.4, 12.8)])
# LOADOUT (harness): 工, craft — top bar, stem, base, on a round seal
seal("seal-loadout", 223, True, [R(11, 6.5, 6.2, 17.5, 7.9), R(12, 11.15, 7.9, 12.85, 16.1), R(13, 5, 16.1, 19, 17.9)])
# PULL LOG (uplink, updates): 上, up — a stem, its short right arm, the base line
seal("seal-uplink", 227, False, [R(21, 10.4, 4.8, 12.1, 17.6), R(22, 12.1, 10.2, 17.2, 11.8), R(23, 5, 17.6, 19, 19.2)])
# ARCHIVE: 回, kept within — a frame within a frame, on a round seal
seal("seal-archive", 229, True, [
    R(31, 5.6, 5.6, 18.4, 7), R(32, 5.6, 17, 18.4, 18.4), R(33, 5.6, 7, 7, 17), R(34, 17, 7, 18.4, 17),
    R(35, 9.6, 9.6, 14.4, 10.9), R(36, 9.6, 13.1, 14.4, 14.4), R(37, 9.6, 10.9, 10.9, 13.1), R(38, 13.1, 10.9, 14.4, 13.1)])
# ABACUS (telemetry, #153): a frame with its beam, three rods, beads pushed to it
seal("seal-telemetry", 233, False, [
    R(41, 4.6, 4.8, 19.4, 6.2), R(42, 4.6, 17.8, 19.4, 19.2), R(43, 4.6, 6.2, 6, 17.8), R(44, 18, 6.2, 19.4, 17.8), R(45, 6, 9.8, 18, 11),
    R(46, 7.4, 7.3, 9.6, 8.7), R(47, 10.9, 6.9, 13.1, 8.3), R(48, 14.4, 7.3, 16.6, 8.7),
    R(49, 7.4, 12, 9.6, 13.5), R(50, 10.9, 12, 13.1, 13.5), R(51, 10.9, 14.4, 13.1, 15.9), R(52, 14.4, 15.1, 16.6, 16.6)])

# ---- arrows (#31): two strokes of a brush, a chevron that turns open; the active filter a dot in it
def along(paths, p0, p1, t):
    """Lays a horizontal stroke drawn in a (length × t) box along the segment p0 → p1."""
    (x0, y0), (x1, y1) = p0, p1
    L = math.hypot(x1 - x0, y1 - y0); ux, uy = (x1 - x0) / L, (y1 - y0) / L
    return mapxy(paths, lambda x, y: (x0 + ux * x - uy * (y - t / 2), y0 + uy * x + ux * (y - t / 2)))

def chevron(seed, t=2.6):
    """Two strokes of a brush meeting at a point on the right: > (turned 90° when open)."""
    tip, top, bot = (9.6, 6.0), (3.0, 1.4), (3.0, 10.6)
    L = math.hypot(tip[0] - top[0], tip[1] - top[1])
    a = stroke2(seed, L, t, rough=0.08, wobble=0.04, taper_in=0.25, taper_out=0.45, in_len=0.12, out_len=0.3, holes=1, edge_holes=0, hole_from=0.6)
    b = stroke2(seed + 1, L, t, rough=0.08, wobble=0.04, taper_in=0.2, taper_out=0.75, in_len=0.1, out_len=0.45, holes=1, edge_holes=1, hole_from=0.5)
    return along(a, top, tip, t) + along(b, tip, bot, t)

arrow = chevron(301)
mask_file("mask-arrow", arrow, 12, 12)
mask_file("mask-arrow-filter", chevron(311) + [(d, 1.0) for d, _ in blob(317, r=1.7, cx=3.2, cy=6, rough=0.18, lobes=0)], 12, 12)

# ---- connectors (#31) ------------------------------------------------------------------
# a dry horizontal stroke for the worktree rule and the tree buttons' lines (stretched to any length)
mask_file("mask-connector", stroke2(401, 600, 6, rough=0.12, wobble=0.18, taper_in=0.5, taper_out=0.85, in_len=0.05, out_len=0.5,
                                    holes=9, hole_from=0.2, edge_holes=4, hole_len=(0.04, 0.16)), 600, 6)
# an open outline round a button: four strokes that do not meet at the corners
def outline(seed, w=240, h=30, t=2.4):
    top = shift(stroke2(seed, w * 0.86, t, rough=0.1, wobble=0.15, taper_in=0.55, taper_out=0.9, in_len=0.06, out_len=0.4, holes=4, hole_from=0.4, edge_holes=2), dx=w * 0.035, dy=0.6)
    bot = shift(stroke2(seed + 1, w * 0.9, t, rough=0.1, wobble=0.15, taper_in=0.4, taper_out=0.85, in_len=0.05, out_len=0.45, holes=4, hole_from=0.35, edge_holes=2), dx=w * 0.08, dy=h - t - 0.6)
    lv = swap_xy(stroke2(seed + 2, h * 0.7, t * 1.4, rough=0.08, taper_in=0.5, taper_out=0.8, in_len=0.15, out_len=0.4, holes=1, edge_holes=0))
    rv = swap_xy(stroke2(seed + 3, h * 0.62, t * 1.4, rough=0.08, taper_in=0.6, taper_out=0.9, in_len=0.15, out_len=0.5, holes=1, edge_holes=0))
    return top + bot + shift(lv, dx=0.4, dy=h * 0.14) + shift(rv, dx=w - t * 1.4 - 0.4, dy=h * 0.22)
mask_file("mask-outline", outline(411), 240, 30)

# ---- session map states (#33): one shape per state, readable without colour or motion
mask_file("mask-state-working", [(d, 1.0) for d, _ in blob(501, r=7.4, cx=10, cy=10, rough=0.16, lobes=2)], 20, 20)
mask_file("mask-state-blocked", [(band(511, 10, 10, 7.6, 2.2, 0, 2 * math.pi, taper=0.15) + band(513, 10, 10, 3.6, 2.0, 0, 2 * math.pi, taper=0.15), 1.0)], 20, 20)
mask_file("mask-state-recent", [(disc(521, 10, 11.2, 7.6, a0=math.pi, a1=2 * math.pi, chord=True, rough=0.12), 1.0)], 20, 20)
mask_file("mask-state-idle", [(band(531, 10, 10, 6.6, 2.4, math.radians(-60), math.radians(235), taper=0.8, rough=0.18), 1.0)], 20, 20)
# shell: a short indigo smear, centred in the same 20×20 box
mask_file("mask-state-shell", shift(stroke2(541, 17, 6.5, bend=0.15, rough=0.12, wobble=0.1, taper_in=0.35, taper_out=0.8, in_len=0.12, out_len=0.5, holes=2, edge_holes=1, hole_from=0.45), dx=1.5, dy=6.8), 20, 20)

# ---- soft edges of messages and steps (#34) --------------------------------------------
# A fill's edge: solid towards the inside (y = h), dry and ragged towards the outside (y = 0).
def edge_strip(seed, w=1000, h=14):
    rng = random.Random(seed)
    ragged = noise1d(rng, 5, 9.0)
    dry = noise1d(rng, 4, 23.0)
    n = 160
    top = [(w * k / n, h * (0.18 + 0.32 * (0.5 + 0.5 * ragged(k / n)))) for k in range(n + 1)]
    body = ring(top + [(w, h), (0, h)])
    paths = [(body, 1.0)]
    # dry streaks along the length, only in the outer half
    gaps = []
    for i in range(14):
        x0 = rng.uniform(0, w * 0.95); x1 = min(w, x0 + rng.uniform(w * 0.02, w * 0.09))
        y = h * rng.uniform(0.42, 0.62); hh = h * rng.uniform(0.04, 0.08)
        gaps.append(ring([(x0, y), ((x0 + x1) / 2, y - hh), (x1, y), ((x0 + x1) / 2, y + hh)]))
    paths = [(body + "".join(gaps), 1.0), (ring([(w * k / n, h * (0.06 + 0.2 * (0.5 + 0.5 * dry(k / n)))) for k in range(n + 1)] + [(w, h), (0, h)]), 0.22)]
    return paths
def flip_y(paths, h):
    return mapxy(paths, lambda x, y: (x, h - y))
top_edge = edge_strip(601)
mask_file("mask-edge-top", top_edge, 1000, 14)
mask_file("mask-edge-bottom", flip_y(edge_strip(607), 14), 1000, 14)
mask_file("mask-edge-left", swap_xy(edge_strip(613)), 14, 1000)
mask_file("mask-edge-right", mapxy(swap_xy(edge_strip(619)), lambda x, y: (14 - x, y)), 14, 1000)
# the rim: a thin dry line along an edge, broken in places (the real edge of a message)
def rim_line(seed, w=1000, h=4):
    return stroke2(seed, w, h, rough=0.14, wobble=0.2, taper_in=0.6, taper_out=0.85, in_len=0.04, out_len=0.3, holes=10, hole_from=0.1, edge_holes=5, hole_len=(0.03, 0.12))
mask_file("mask-rim-h", rim_line(631), 1000, 4)
mask_file("mask-rim-v", swap_xy(rim_line(641)), 4, 1000)

# ---- QuotaBar (#35): three vertical prints of a flat brush, each edge its own ----------
for i, seed in enumerate((701, 709, 719)):
    name = "mask-segment" if i == 0 else f"mask-segment-{i + 1}"
    mask_file(name, swap_xy(stroke2(seed, 14, 10, rough=0.16, wobble=0.08, taper_in=0.25 + 0.08 * i, taper_out=0.4, in_len=0.18, out_len=0.32,
                                     holes=1 + (i % 2), edge_holes=1, hole_from=0.55, hole_w=(0.03, 0.07))), 10, 14)

# ---- a dialog's paper (#36): ragged left and right sides, solid inside --------------------
mask_file("mask-paper-left", swap_xy(edge_strip(801, h=10)), 10, 1000)
mask_file("mask-paper-right", mapxy(swap_xy(edge_strip(809, h=10)), lambda x, y: (10 - x, y)), 10, 1000)

# ---- strokes coloured per variant (lines.ts) ------------------------------------------
STROKES = {
    # the worktree's vertical guide: a long dry stroke, laid in two pieces
    "ruleConnector": (swap_xy(stroke2(901, 1000, 6, rough=0.1, wobble=0.12, taper_in=0.5, taper_out=0.85, in_len=0.04, out_len=0.5, holes=8, hole_from=0.2, edge_holes=4, halo=0.2)), 6, 1000),
    # between two tabs: one short vertical stroke
    "ruleTab": (swap_xy(stroke2(911, 40, 5, rough=0.1, wobble=0.1, taper_in=0.4, taper_out=0.85, in_len=0.15, out_len=0.5, holes=2, hole_from=0.4, edge_holes=1)), 5, 40),
}
lines = [
    "/**",
    " * Strokes of ZEN-FIX (#31, #34) the Zen theme colours per variant, like strokes.ts: path data in",
    " * a `w`×`h` box, stretched to the edge they draw. Generated by scripts/zen-art/marks.py from",
    " * fixed seeds; do not edit by hand.",
    " */",
    'import type { StrokeShape } from "./strokes";',
    "",
]
for name, (paths, w, h) in STROKES.items():
    data = {"w": w, "h": h, "paths": [[d, round(o, 2)] for d, o in paths]}
    lines.append(f"export const {name}: StrokeShape = {json.dumps(data, separators=(',', ':'))};")
with open(os.path.join(ROOT, "src/theme/themes/zen/lines.ts"), "w") as f:
    f.write("\n".join(lines) + "\n")
print("marks written")

# ---- the key cap of KeyButton (#38): ENTER pressed as an oblong hanko ------------------
mask_file("mask-key-cap", [(stamp_rect(911, 52, 20), 1.0)], 52, 20)
