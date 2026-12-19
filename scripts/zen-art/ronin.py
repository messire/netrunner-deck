"""Writes the marks of «Path of the Ronin» (#54-#56): the three-part brush stroke under section
titles, the selected run and the Send key; the seals of the three sidebar panels; the open ensō
of the quota ring.

    python3 scripts/zen-art/ronin.py

Fixed seeds, the same files on every run. Masks are white on transparent (the alpha is the mask).

The stroke comes in three files so that it can take any width without stretching its ends:
`mask-brush-head.svg` (where the brush lands, dense and round), `mask-brush-body.svg` (an even
stretch, laid at any width) and `mask-brush-tail.svg` (the brush lifting, dry bristle streaks).
The edges meet at the same heights at both seams.
"""
import math, os, random, sys
sys.path.insert(0, os.path.dirname(__file__))
from brush import noise1d, ring, fmt

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "../.."))
ASSETS = os.path.join(ROOT, "src/assets/zen")

def write(name, body, w, h):
    with open(os.path.join(ASSETS, f"{name}.svg"), "w") as f:
        f.write(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {fmt(w)} {fmt(h)}" preserveAspectRatio="none">{body}</svg>\n')

def mask_file(name, paths, w, h):
    body = "".join((f'<path d="{d}" fill-opacity="{fmt(o)}"/>' if o < 0.999 else f'<path d="{d}"/>') for d, o in paths)
    write(name, f'<g fill="#fff" fill-rule="evenodd">{body}</g>', w, h)

# ---- the three-part stroke (#54, reused by #55) ----------------------------------------
H = 40.0
TOP, BOT = 5.0, 35.0          # the edges at both seams
HEAD_W, BODY_W, TAIL_W = 48.0, 400.0, 120.0

def head(seed):
    """The brush lands: a blunt, slightly overhanging round start, full ink."""
    rng = random.Random(seed)
    nz = noise1d(rng, 4, 2.0)
    pts = [(HEAD_W, TOP)]
    # top edge from the seam back to the start, rising a little where the brush pressed
    for k in range(1, 12):
        t = k / 12
        x = HEAD_W * (1 - t) + 14 * t
        pts.append((x, TOP - 1.6 * math.sin(math.pi * t) + 0.5 * math.sin(math.pi * t) * nz(t)))
    # the round landing, a little wider than the body
    for k in range(0, 25):
        a = -math.pi / 2 - math.pi * k / 24
        r = (BOT - TOP) / 2 + 1.2
        pts.append((15 + 13 * math.cos(a) + 0.6 * nz(0.3 + k / 40), (TOP + BOT) / 2 + r * math.sin(a) + 0.5 * nz(0.7 + k / 40)))
    for k in range(1, 13):
        t = k / 12
        x = 14 + (HEAD_W - 14) * t
        pts.append((x, BOT + 1.2 * math.sin(math.pi * t) + 0.5 * math.sin(math.pi * t) * nz(0.5 + t / 2)))
    return [(ring(pts), 1.0)]

def body(seed):
    """An even stretch: the edges waver slowly and meet the seams at TOP and BOT."""
    rng = random.Random(seed)
    up, dn = noise1d(rng, 3, 1.5), noise1d(rng, 3, 1.5)
    n = 60
    win = lambda t: math.sin(math.pi * t) ** 0.7
    top = [(BODY_W * k / n, TOP + 1.1 * win(k / n) * up(k / n)) for k in range(n + 1)]
    bot = [(BODY_W * k / n, BOT + 1.1 * win(k / n) * dn(k / n)) for k in range(n + 1)]
    # a few faint dry streaks along the length, well inside, so a label on it stays on ink
    streaks = []
    for i in range(3):
        x0 = rng.uniform(0.1, 0.7) * BODY_W; x1 = x0 + rng.uniform(0.08, 0.2) * BODY_W
        y = rng.choice((TOP + 2.2, BOT - 2.2)); hh = 0.35
        streaks.append(ring([(x0, y), ((x0 + x1) / 2, y - hh), (x1, y), ((x0 + x1) / 2, y + hh)]))
    return [(ring(top + bot[::-1]) + "".join(streaks), 1.0)]

def tail(seed):
    """The brush lifts: the edges close in, bristles split into dry streaks, a ragged comb at the end."""
    rng = random.Random(seed)
    nz = noise1d(rng, 4, 3.0)
    n = 48
    mid = (TOP + BOT) / 2 + 1.5
    top, bot = [], []
    for k in range(n + 1):
        t = k / n
        close = t ** 1.6
        top.append((TAIL_W * 0.92 * t, TOP + (mid - 5 - TOP) * close + 0.8 * min(1.0, t * 6) * nz(t)))
        bot.append((TAIL_W * 0.92 * t, BOT - (BOT - mid - 4) * close + 0.8 * min(1.0, t * 6) * nz(t + 0.5)))
    # the comb: bristle tips of different lengths across the end
    comb = []
    tips = 7
    y0, y1 = top[-1][1], bot[-1][1]
    for i in range(tips):
        u0 = i / tips; u1 = (i + 0.55) / tips
        x = TAIL_W * 0.92 + rng.uniform(0.0, TAIL_W * 0.08)
        comb += [(TAIL_W * 0.92, y0 + (y1 - y0) * u0), (x, y0 + (y1 - y0) * (u0 + u1) / 2), (TAIL_W * 0.92, y0 + (y1 - y0) * u1)]
    outline = ring(top + comb + bot[::-1])
    # dry streaks: more and longer towards the end; the first third stays solid
    gaps = []
    for i in range(16):
        f = rng.uniform(0.3, 0.98)
        x0 = TAIL_W * f; x1 = min(TAIL_W * 0.99, x0 + TAIL_W * rng.uniform(0.08, 0.3) * f)
        y = rng.uniform(TOP + 3, BOT - 3); hh = rng.uniform(0.3, 0.9) * (0.5 + f)
        gaps.append(ring([(x0, y), ((x0 + x1) / 2, y - hh), (x1, y), ((x0 + x1) / 2, y + hh)]))
    # the outermost bristles left behind: faint
    fringe = []
    for i in range(5):
        x0 = TAIL_W * rng.uniform(0.55, 0.8); x1 = TAIL_W * rng.uniform(0.9, 1.0)
        y = rng.choice((rng.uniform(TOP + 1, TOP + 4), rng.uniform(BOT - 4, BOT - 1)))
        fringe.append(ring([(x0, y), (x1, y + rng.uniform(-1.5, 1.5)), (x1, y + 0.7), (x0, y + 0.9)]))
    return [(outline + "".join(gaps), 1.0), ("".join(fringe), 0.45)]

mask_file("mask-brush-head", head(1001), HEAD_W, H)
mask_file("mask-brush-body", body(1003), BODY_W, H)
mask_file("mask-brush-tail", tail(1007), TAIL_W, H)

# ---- seals of the three panels (#54): the seals of #31, a glyph carved out -------------
def rough_rect(seed, x0, y0, x1, y1, rough=0.35, n=6):
    rng = random.Random(seed)
    pts = []
    def edge(ax, ay, bx, by):
        for k in range(n):
            t = k / n
            pts.append((ax + (bx - ax) * t + rng.uniform(-rough, rough), ay + (by - ay) * t + rng.uniform(-rough, rough)))
    edge(x0, y0, x1, y0); edge(x1, y0, x1, y1); edge(x1, y1, x0, y1); edge(x0, y1, x0, y0)
    return ring(pts)

def stamp_square(seed, s=24, inset=1.2, rough=0.5):
    rng = random.Random(seed)
    nz = noise1d(rng, 5, 3.0)
    pts, n = [], 18
    a, b = inset, s - inset
    k = 0
    for (x0, y0, x1, y1) in [(a, a, b, a), (b, a, b, b), (b, b, a, b), (a, b, a, a)]:
        for i in range(n):
            t = i / n
            x, y = x0 + (x1 - x0) * t, y0 + (y1 - y0) * t
            pull = 0.9 * (1 - math.sin(math.pi * t)) ** 6
            x += (s / 2 - x) * pull * 0.08; y += (s / 2 - y) * pull * 0.08
            d = rough * nz(k / (4 * n)); k += 1
            nx, ny = (y1 - y0), -(x1 - x0)
            ln = math.hypot(nx, ny) or 1
            pts.append((x + d * nx / ln, y + d * ny / ln))
    return ring(pts)

def stamp_round(seed, s=24, inset=1.2, rough=0.06):
    rng = random.Random(seed)
    rad = noise1d(rng, 4, 2.0)
    r = s / 2 - inset
    return ring([(s / 2 + r * (1 + rough * rad(k / 56)) * math.cos(2 * math.pi * k / 56), s / 2 + r * (1 + rough * rad(k / 56)) * math.sin(2 * math.pi * k / 56)) for k in range(57)])

def seal(name, seed, round_, carve):
    s = 24
    stamp = stamp_round(seed, s) if round_ else stamp_square(seed, s)
    mask_file(name, [(stamp + "".join(carve), 1.0)], s, s)

R = rough_rect
# RUNS: 川, streams — three strokes running down, the work in flight
seal("seal-runs", 1101, False, [R(1, 6.2, 6, 7.8, 18.6), R(2, 11.2, 5, 12.8, 18), R(3, 16.2, 5, 17.8, 19)])
# IDENTITIES: 主, the one who holds it — a dot, three bars and the stem, on a round seal
seal("seal-identities", 1103, True, [
    R(11, 11, 4.4, 13, 6), R(12, 6.4, 7.4, 17.6, 8.9), R(13, 7.4, 11.4, 16.6, 12.8), R(14, 5.6, 16.6, 18.4, 18.1),
    R(15, 11.25, 8.9, 12.75, 11.4), R(16, 11.25, 12.8, 12.75, 16.6)])
# ACTIVITY MATRIX: 目, the eye that watches — a tall frame with two bars inside
seal("seal-map", 1107, False, [
    R(21, 7, 4.6, 17, 6.1), R(22, 7, 17.9, 17, 19.4), R(23, 7, 6.1, 8.5, 17.9), R(24, 15.5, 6.1, 17, 17.9),
    R(25, 8.5, 10, 15.5, 11.3), R(26, 8.5, 13.7, 15.5, 15)])

# ---- the ensō of the quota ring (#56) --------------------------------------------------
def enso(seed, s=48.0):
    """An open ring drawn clockwise from the top: dense where the brush lands, thinning to a dry
    tail that stops short of the start. The theme fills it with a conic gradient from the top, so
    the ink follows the brush."""
    rng = random.Random(seed)
    ro, ri = noise1d(rng, 4, 2.0), noise1d(rng, 4, 2.0)
    cx = cy = s / 2
    r, w = s * 0.38, s * 0.13
    a0, a1 = -math.pi / 2 + 0.06, -math.pi / 2 + 2 * math.pi * 0.95
    n = 120
    out, inn = [], []
    for k in range(n + 1):
        t = k / n
        a = a0 + (a1 - a0) * t
        press = 1.0 if t < 0.55 else max(0.12, 1 - ((t - 0.55) / 0.45) ** 1.3 * 0.88)
        land = 1 + 0.25 * max(0.0, 1 - t / 0.08)
        hw = w / 2 * press * land
        rr = r + 0.4 * (1 - t)
        out.append((cx + (rr + hw + 0.5 * ro(t)) * math.cos(a), cy + (rr + hw + 0.5 * ro(t)) * math.sin(a)))
        inn.append((cx + (rr - hw + 0.5 * ri(t)) * math.cos(a), cy + (rr - hw + 0.5 * ri(t)) * math.sin(a)))
    body = ring(out + inn[::-1])
    gaps = []
    for i in range(9):
        t0 = rng.uniform(0.6, 0.95); t1 = min(0.99, t0 + rng.uniform(0.03, 0.08))
        off = rng.uniform(-0.25, 0.25) * w
        pts = []
        for k in range(9):
            t = t0 + (t1 - t0) * k / 8
            a = a0 + (a1 - a0) * t
            d = 0.35 * math.sin(math.pi * k / 8)
            pts.append((cx + (r + off + d) * math.cos(a), cy + (r + off + d) * math.sin(a)))
        for k in range(8, -1, -1):
            t = t0 + (t1 - t0) * k / 8
            a = a0 + (a1 - a0) * t
            d = 0.35 * math.sin(math.pi * k / 8)
            pts.append((cx + (r + off - d) * math.cos(a), cy + (r + off - d) * math.sin(a)))
        gaps.append(ring(pts))
    return [(body + "".join(gaps), 1.0)]

mask_file("mask-enso", enso(1201), 48, 48)
print("ronin marks written")
