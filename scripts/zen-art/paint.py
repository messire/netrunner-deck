"""Paints the Zen theme's pictures (ZEN-01 #26) with numpy and Pillow, from fixed seeds:

  washi-{dark,light}.jpg       tileable rice-paper ground for the side and main panels
  landscape-{dark,light}.webp  mountains in mist, a pine on a rock, an open ensō and a small seal
                               (transparent above the mountains; sits at the foot of the right panel)
  mist-{dark,light}.webp       the bands of mist laid over the landscape (they clear once)
  enso-{dark,light}.webp       the working glyph: 60 frames of an ensō being drawn (56×56 each)

    python3 scripts/zen-art/paint.py

Nothing here is traced or sampled from another picture: ridges are midpoint displacement,
textures filtered noise, the pine and the ensō brush marks laid along curves.
"""
import math, os
import numpy as np
from PIL import Image, ImageDraw

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "../.."))
OUT = os.path.join(ROOT, "src/assets/zen")
os.makedirs(OUT, exist_ok=True)

def fnoise(h, w, beta, seed):
    """Periodic fractal noise in [0, 1] (1/f^beta spectrum): tiles without a seam."""
    r = np.random.default_rng(seed)
    F = np.fft.fft2(r.standard_normal((h, w)))
    fy = np.fft.fftfreq(h)[:, None]; fx = np.fft.fftfreq(w)[None, :]
    f = np.sqrt(fx ** 2 + fy ** 2); f[0, 0] = 1
    out = np.real(np.fft.ifft2(F / f ** beta))
    return (out - out.min()) / (out.max() - out.min())

def blur(a, sigma):
    if sigma <= 0: return a
    p = int(3 * sigma) + 2
    b = np.pad(a, p, mode="reflect")
    h, w = b.shape
    fy = np.fft.fftfreq(h)[:, None]; fx = np.fft.fftfreq(w)[None, :]
    g = np.exp(-2 * (math.pi * sigma) ** 2 * (fx ** 2 + fy ** 2))
    return np.real(np.fft.ifft2(np.fft.fft2(b) * g))[p:-p, p:-p]

def ridge(n, seed, rough=0.55, amp=1.0):
    """Midpoint displacement: a mountain ridge of n+1 points, values around 0."""
    r = np.random.default_rng(seed)
    size = 1
    while size < n: size *= 2
    y = np.zeros(size + 1); y[0], y[-1] = r.uniform(-amp, amp, 2)
    step, scale = size, amp
    while step > 1:
        half = step // 2
        for i in range(half, size, step):
            y[i] = (y[i - half] + y[i + half]) / 2 + r.uniform(-scale, scale)
        scale *= rough; step = half
    return np.interp(np.linspace(0, size, n + 1), np.arange(size + 1), y)

def hexrgb(h): return np.array([int(h[i:i + 2], 16) for i in (1, 3, 5)], float) / 255

class Canvas:
    """Premultiplied RGBA, painted back to front."""
    def __init__(self, w, h):
        self.w, self.h = w, h
        self.c = np.zeros((h, w, 3)); self.a = np.zeros((h, w))
    def over(self, alpha, color):
        alpha = np.clip(alpha, 0, 1)
        col = hexrgb(color) if isinstance(color, str) else color
        self.c = col * alpha[..., None] + self.c * (1 - alpha[..., None])
        self.a = alpha + self.a * (1 - alpha)
    def image(self, size=None):
        a = np.clip(self.a, 1e-6, 1)
        rgb = np.clip(self.c / a[..., None], 0, 1)
        img = Image.fromarray(np.dstack([rgb * 255, self.a * 255]).astype(np.uint8), "RGBA")
        return img.resize(size, Image.LANCZOS) if size else img

def mask(w, h, draw):
    im = Image.new("L", (w, h), 0); draw(ImageDraw.Draw(im)); return np.asarray(im, float) / 255

# ---------------------------------------------------------------- brush marks along a curve
def brush_curve(d, pts, widths, ink=255):
    """A stroke along a polyline: consecutive quads between the widths at each point."""
    for (x0, y0), (x1, y1), w0, w1 in zip(pts, pts[1:], widths, widths[1:]):
        dx, dy = x1 - x0, y1 - y0; L = math.hypot(dx, dy) or 1
        nx, ny = -dy / L, dx / L
        d.polygon([(x0 + nx * w0, y0 + ny * w0), (x1 + nx * w1, y1 + ny * w1), (x1 - nx * w1, y1 - ny * w1), (x0 - nx * w0, y0 - ny * w0)], fill=ink)
        d.ellipse([x1 - w1, y1 - w1, x1 + w1, y1 + w1], fill=ink)

def bezier(p0, p1, p2, p3, n=60):
    return [((1 - t) ** 3 * p0[0] + 3 * (1 - t) ** 2 * t * p1[0] + 3 * (1 - t) * t ** 2 * p2[0] + t ** 3 * p3[0],
             (1 - t) ** 3 * p0[1] + 3 * (1 - t) ** 2 * t * p1[1] + 3 * (1 - t) * t ** 2 * p2[1] + t ** 3 * p3[1]) for t in np.linspace(0, 1, n)]

def enso_alpha(S, progress=1.0, seed=7, thick=0.09, start=-1.75, sweep=5.65, rough=0.012):
    """An open ensō drawn to `progress` (0..1) in an S×S alpha map: a loaded landing, the ink
    thinning as the brush travels, the end splitting into dry bristles."""
    if progress <= 0: return np.zeros((S, S))
    r = np.random.default_rng(seed)
    cx = cy = S / 2; R = S * 0.355
    n = 320
    wob = ridge(n, seed + 1, 0.55, 1.0); tn = ridge(n, seed + 2, 0.5, 1.0)
    eo, ei = ridge(n, seed + 3, 0.7, 1.0), ridge(n, seed + 4, 0.7, 1.0)
    def width(t): return S * thick * (0.7 + 0.3 * min(1, t / 0.05) ** 0.5) * (1 - 0.8 * t ** 1.5) * (1 + 0.1 * tn[int(t * n)])
    def at(t, c):  # c: -1 inner edge .. 1 outer edge
        a = start + sweep * t
        rr = R * (1 + 0.025 * wob[int(t * n)] + 0.035 * math.cos(2 * a + 0.6)) + c * width(t) / 2
        return cx + rr * math.cos(a), cy + rr * math.sin(a)
    ts = np.linspace(0, progress, max(3, int(n * progress)))
    outer = [at(t, 1 + rough * S / max(1, width(t)) * eo[int(t * n)]) for t in ts]
    inner = [at(t, -1 + rough * S / max(1, width(t)) * ei[int(t * n)]) for t in ts]
    k = 4; N = S * k
    im = Image.new("L", (N, N), 0); d = ImageDraw.Draw(im)
    d.polygon([(x * k, y * k) for x, y in outer + inner[::-1]], fill=255)
    for t in (0.0, ts[-1]):  # round caps: where the brush lands and where it is now
        x, y = at(t, 0); w = width(t) / 2 * k
        d.ellipse([x * k - w, y * k - w, x * k + w, y * k + w], fill=255)
    # dry gaps: slivers along the stroke, more of them and longer towards its end
    for i in range(16):
        t0 = r.uniform(0.3, 0.95) ** 0.7
        t1 = min(0.995, t0 + r.uniform(0.04, 0.22))
        if t0 >= progress: continue
        t1 = min(t1, progress)
        c = r.uniform(-0.7, 0.7); hw = r.uniform(0.05, 0.14)
        tt = np.linspace(t0, t1, 24)
        up = [at(t, c + hw * math.sin(math.pi * j / 23) ** 0.7) for j, t in enumerate(tt)]
        dn = [at(t, c - hw * math.sin(math.pi * j / 23) ** 0.7) for j, t in enumerate(tt)]
        d.polygon([(x * k, y * k) for x, y in up + dn[::-1]], fill=0)
    a = np.asarray(im.resize((S, S), Image.LANCZOS), float) / 255
    tex = fnoise(S, S, 0.85, seed + 5)
    return np.clip(a * (0.78 + 0.3 * tex), 0, 1)

# ---------------------------------------------------------------- rice paper
def washi(seed, base, fiber, speck, size=512):
    r = np.random.default_rng(seed)
    mott = fnoise(size, size, 1.35, seed) - 0.5
    grain = fnoise(size, size, 0.35, seed + 1) - 0.5
    img = np.ones((size, size, 3)) * hexrgb(base)
    img += (mott * 0.045 + grain * 0.02)[..., None]
    # fibres: thin curved strands, wrapped at the edges so the tile has no seam
    fib = Image.new("L", (size * 3, size * 3), 0); d = ImageDraw.Draw(fib)
    for _ in range(420):
        x, y = r.uniform(size, 2 * size, 2); a = r.uniform(0, math.pi); L = r.uniform(12, 70); bend = r.uniform(-0.6, 0.6)
        pts = [(x + L * t * math.cos(a + bend * t), y + L * t * math.sin(a + bend * t)) for t in np.linspace(0, 1, 12)]
        d.line(pts, fill=int(r.uniform(50, 150)), width=1)
    f = np.asarray(fib, float) / 255
    f = sum(f[i * size:(i + 1) * size, j * size:(j + 1) * size] for i in range(3) for j in range(3))
    f = blur(np.clip(f, 0, 1), 0.6)
    img = img * (1 - f[..., None] * 0.55) + hexrgb(fiber) * f[..., None] * 0.55
    # specks of bark in the pulp
    for _ in range(60):
        x, y = r.integers(0, size, 2); s = r.uniform(0.6, 1.6)
        yy, xx = np.ogrid[:size, :size]
        dd = ((xx - x + size // 2) % size - size // 2) ** 2 + ((yy - y + size // 2) % size - size // 2) ** 2
        m = np.exp(-dd / (2 * s * s)) * r.uniform(0.15, 0.4)
        img = img * (1 - m[..., None]) + hexrgb(speck) * m[..., None]
    return Image.fromarray((np.clip(img, 0, 1) * 255).astype(np.uint8))

# ---------------------------------------------------------------- the landscape
def landscape(mode):
    W, H = 760, 1000
    P = {
        "dark": dict(glow="#cfc5b4", far="#7b766c", far2="#635e56", mid="#4e4a44", near="#3a3631", rock="#4a453f", ink="#0f0d0c",
                     wash="#4a453f", mist="#c9c0b1", enso="#cfc4b1", seal="#b23b2c", seal_hole="#1c1916", glow_a=0.16),
        "light": dict(glow="#ffffff", far="#bdb6a8", far2="#a39c8f", mid="#867f74", near="#5e5850", rock="#3a3630", ink="#1b1815",
                      wash="#9b9488", mist="#f6efe2", enso="#3a342e", seal="#b5382a", seal_hole="#efe6d4", glow_a=0.0),
    }[mode]
    cv = Canvas(W, H)
    yy = np.arange(H)[:, None].astype(float)
    xx = np.arange(W)[None, :].astype(float)
    tex = fnoise(H, W, 1.1, 5)
    tex2 = fnoise(H, W, 0.6, 6)
    # a pale glow in the sky behind the far peaks (dark only: light gathers above the mist)
    if P["glow_a"]:
        g = np.exp(-((yy - 520) / 230) ** 2) * np.exp(-((xx - 330) / 420) ** 2) * P["glow_a"]
        cv.over(g * (0.8 + 0.4 * tex), P["glow"])
    layers = [  # base line, height, roughness, colour, opacity, fade below the ridge, seed
        (470, 150, 0.56, P["far"], 0.55, 150, 21),
        (560, 130, 0.58, P["far2"], 0.62, 130, 22),
        (655, 120, 0.6, P["mid"], 0.72, 120, 23),
        (760, 110, 0.62, P["near"], 0.82, 110, 24),
    ]
    for base, amp, rough, col, op, fade, seed in layers:
        rg = base + ridge(W - 1, seed, rough, 1.0) * amp * 0.5
        # a few sharp peaks: a second octave pushed up in places
        peaks = np.clip(ridge(W - 1, seed + 50, 0.5, 1.0), 0, None) * amp * 0.55
        rg = rg - peaks
        dist = yy - rg[None, :]
        body = np.clip(dist / 1.4, 0, 1) * np.exp(-np.clip(dist, 0, None) / fade)
        body *= 0.75 + 0.45 * tex
        # the ridge's own dry contour, a darker line that breaks now and then
        line = np.exp(-((dist - 1.5) / 1.6) ** 2) * (tex2 > 0.38) * 0.55
        # cun: short slanted texture strokes down the slopes
        slope = np.clip(np.gradient(rg)[None, :] * 1.0, -1, 1)
        cun = (np.sin((xx * 0.9 + yy * 0.35 * np.sign(slope + 1e-6)) / 2.2) > 0.86) * (dist > 4) * np.exp(-dist / (fade * 0.45)) * (tex2 > 0.55) * 0.35
        cv.over(np.clip(body * op + line + cun, 0, 1), col)
        # mist settling at the foot of each range (paints paper colour back over it)
        mist = np.exp(-((dist - fade * 0.95) / (fade * 0.45)) ** 2) * (0.5 + 0.5 * tex2) * 0.55
        if mode == "light": cv.over(mist * 0.9, P["mist"])
        else: cv.over(mist * 0.24, P["mist"])
    # the rock the pine grows from, rising from the lower right corner: a ragged top drawn in
    # one dry contour, a wash that pales downwards, short slanting texture strokes
    S = 2
    rr = ridge(120, 31, 0.62, 1.0)
    top = []
    for i in range(121):
        t = i / 120
        x = W * S * (1.02 - 0.66 * t)
        y = H * S * (0.86 + 0.16 * t ** 1.8) + rr[i] * 46 - 30 * math.sin(t * math.pi * 1.5)
        top.append((x, y))
    rockpts = [(W * S, H * S)] + top + [(W * S * 0.3, H * S)]
    rock = mask(W * S, H * S, lambda d: d.polygon(rockpts, fill=255))
    edge = mask(W * S, H * S, lambda d: brush_curve(d, top, [3.5 + 2.5 * abs(math.sin(i * 0.37)) for i in range(len(top))]))
    def down2(a): return np.asarray(Image.fromarray((np.clip(a, 0, 1) * 255).astype(np.uint8)).resize((W, H), Image.LANCZOS), float) / 255
    rock, edge = down2(rock), down2(edge)
    rtex = fnoise(H, W, 0.8, 33)
    ytop = np.interp(xx[0], [p[0] / S for p in top[::-1]], [p[1] / S for p in top[::-1]])[None, :]
    depth = np.clip((yy - ytop) / 120, 0, 1)
    cv.over(rock * (0.75 - 0.45 * depth) * (0.7 + 0.5 * rtex), P["rock"])
    # cun: short dry strokes laid down the rock's slope, more of them near its top
    rc = np.random.default_rng(35)
    cim = Image.new("L", (W * S, H * S), 0); cd = ImageDraw.Draw(cim)
    for _ in range(70):
        i = int(rc.uniform(2, 118)); x0, y0 = top[i]
        y0 += rc.uniform(8, 90) * S * rc.uniform(0.3, 1) ** 2
        a = math.radians(rc.uniform(58, 78)); L = rc.uniform(18, 46) * S
        pts = [(x0 - L * t * math.cos(a) * 0.45, y0 + L * t * math.sin(a)) for t in np.linspace(0, 1, 10)]
        brush_curve(cd, pts, [rc.uniform(1.2, 2.6) * (1 - 0.6 * t) for t in np.linspace(0, 1, 10)], ink=int(rc.uniform(120, 230)))
    cun = down2(np.asarray(cim, float) / 255) * rock * (0.55 + 0.6 * rtex)
    cv.over(np.clip(cun * 0.7 + edge * (rtex > 0.3) * 0.9, 0, 1), P["ink"])
    # the pine: a leaning trunk, a few limbs, pads of needles in fans
    Wi, Hi = W * S, H * S
    r = np.random.default_rng(41)
    # the foot sits just under the rock's ragged top, where the lip below covers it
    by = float(np.interp(0.85 * Wi, [p[0] for p in top[::-1]], [p[1] for p in top[::-1]])) + 14 * S
    trunk = bezier((0.85 * Wi, by), (0.86 * Wi, by - 0.1 * Hi), (0.7 * Wi, 0.72 * Hi), (0.6 * Wi, 0.6 * Hi), 80)
    tw = [30 - 21 * (i / 79) ** 0.8 for i in range(80)]
    wood = mask(Wi, Hi, lambda d: brush_curve(d, trunk, tw))
    limbs = []
    for k, (t, ang, L) in enumerate([(0.35, 3.3, 0.24), (0.55, 3.55, 0.3), (0.7, 2.75, 0.18), (0.82, 3.25, 0.26), (0.95, 2.6, 0.14), (0.6, 0.35, 0.12)]):
        i = int(t * 79); x0, y0 = trunk[i]
        x3, y3 = x0 + math.cos(ang) * L * Wi, y0 + math.sin(ang) * L * Wi * 0.55
        mid1 = (x0 + (x3 - x0) * 0.35, y0 + (y3 - y0) * 0.35 - r.uniform(10, 40))
        mid2 = (x0 + (x3 - x0) * 0.7, y0 + (y3 - y0) * 0.7 + r.uniform(-20, 20))
        pts = bezier((x0, y0), mid1, mid2, (x3, y3), 40)
        limbs.append(pts)
        ws = [max(2.0, tw[i] * 0.55 * (1 - j / 45)) for j in range(40)]
        wood = np.maximum(wood, mask(Wi, Hi, lambda d, pts=pts, ws=ws: brush_curve(d, pts, ws)))
    bark = fnoise(Hi, Wi, 0.7, 43)
    wood = wood * (0.7 + 0.45 * bark) * (1 - 0.5 * (blur(bark, 1) > 0.7))
    # needle pads: soft wash clouds with fans of needles on top
    wash = np.zeros((Hi, Wi)); needles = np.zeros((Hi, Wi))
    centres = []
    for pts in limbs:
        for t in (0.55, 0.8, 1.0):
            centres.append(pts[min(len(pts) - 1, int(t * (len(pts) - 1)))])
    centres += [trunk[-1], trunk[70]]
    im_w = Image.new("L", (Wi, Hi), 0); dw = ImageDraw.Draw(im_w)
    im_n = Image.new("L", (Wi, Hi), 0); dn = ImageDraw.Draw(im_n)
    for (cx, cy) in centres:
        pw, ph = r.uniform(80, 135), r.uniform(28, 44)
        dw.ellipse([cx - pw, cy - ph * 1.1, cx + pw, cy + ph * 0.6], fill=int(r.uniform(120, 190)))
        for f in range(r.integers(4, 7)):
            fx, fy = cx + r.uniform(-pw * 0.8, pw * 0.8), cy + r.uniform(-ph * 0.6, ph * 0.2)
            for q in range(26):
                a = -math.pi / 2 + (q / 25 - 0.5) * math.radians(150) + r.uniform(-0.05, 0.05)
                L = r.uniform(20, 38) * (0.75 + 0.25 * math.cos((q / 25 - 0.5) * math.pi))
                dn.line([(fx, fy), (fx + L * math.cos(a), fy + L * math.sin(a) * 0.75)], fill=255, width=2)
    wash = blur(np.asarray(im_w, float) / 255, 6)
    needles = np.asarray(im_n, float) / 255
    def down(a): return np.asarray(Image.fromarray((np.clip(a, 0, 1) * 255).astype(np.uint8)).resize((W, H), Image.LANCZOS), float) / 255
    cv.over(down(wash) * 0.55, P["wash"])
    cv.over(down(wood), P["ink"])
    # the rock's lip again over the foot of the trunk, so the pine grows out of it
    cv.over(rock * np.clip((yy - ytop - 4) / 8, 0, 1) * (0.75 - 0.45 * depth) * (0.7 + 0.5 * rtex), P["rock"])
    cv.over(cun * 0.7 * np.clip((yy - ytop - 4) / 8, 0, 1), P["ink"])
    cv.over(down(needles) * 0.92, P["ink"])
    # an open ensō in the sky, and a small seal beside it
    E = 300
    e = enso_alpha(E, 1.0, seed=7)
    ea = np.zeros((H, W)); ex, ey = 455, 170
    ea[ey:ey + E, ex:ex + E] = e[:min(E, H - ey), :min(E, W - ex)]
    cv.over(ea * 0.9, P["enso"])
    seal = seal_alpha(40, 3)
    sa = np.zeros((H, W)); sh = np.zeros((H, W)); sx, sy = 690, 390
    sa[sy:sy + 40, sx:sx + 40] = seal[0]; sh[sy:sy + 40, sx:sx + 40] = seal[1]
    cv.over(sa * 0.9, P["seal"])
    # fade the whole picture out towards the top, so it melts into the panel
    fade = np.clip((yy - 120) / 260, 0, 1) ** 1.4
    keep = np.maximum(fade, ((ea > 0) | (sa > 0)).astype(float))
    cv.c *= keep[..., None]; cv.a *= keep
    return cv.image()

def seal_alpha(S, seed):
    """A square seal: a slightly uneven red block with carved lines (alpha of the red, alpha of the cuts)."""
    k = 4; N = S * k
    r = np.random.default_rng(seed)
    ink = Image.new("L", (N, N), 0); d = ImageDraw.Draw(ink)
    e = ridge(40, seed, 0.6, 1.0) * N * 0.012
    m = N * 0.06
    pts = [(m + i / 10 * (N - 2 * m), m + e[i]) for i in range(11)] + [(N - m + e[10 + i], m + i / 10 * (N - 2 * m)) for i in range(11)]
    pts += [(N - m - i / 10 * (N - 2 * m), N - m + e[20 + i]) for i in range(11)] + [(m + e[30 + i] if 30 + i < 41 else m, N - m - i / 10 * (N - 2 * m)) for i in range(11)]
    d.polygon(pts, fill=255)
    cut = Image.new("L", (N, N), 0); c = ImageDraw.Draw(cut)
    t = N * 0.055
    # an inner border, broken at one corner like an old seal
    c.line([(N * .17, N * .17), (N * .83, N * .17), (N * .83, N * .7)], fill=255, width=int(t))
    c.line([(N * .17, N * .3), (N * .17, N * .83), (N * .72, N * .83)], fill=255, width=int(t))
    # the carving: a meander of square turns
    for seg in [[(.3, .3), (.7, .3), (.7, .48), (.42, .48), (.42, .62), (.7, .62)], [(.3, .42), (.3, .72), (.58, .72)], [(.55, .38), (.55, .4)]]:
        c.line([(x * N, y * N) for x, y in seg], fill=255, width=int(t), joint="curve")
    tex = fnoise(N, N, 0.8, seed + 9)
    inkA = np.asarray(ink, float) / 255 * (0.82 + 0.25 * tex)
    cutA = blur(np.asarray(cut, float) / 255, 1.2)
    a = np.clip(inkA * (1 - cutA * 1.1), 0, 1)
    small = lambda x: np.asarray(Image.fromarray((x * 255).astype(np.uint8)).resize((S, S), Image.LANCZOS), float) / 255
    return small(a), small(cutA)

def mist(mode):
    W, H = 760, 1000
    col = {"dark": "#b8af9f", "light": "#f7f1e5"}[mode]
    cv = Canvas(W, H)
    yy = np.arange(H)[:, None].astype(float)
    tex = fnoise(H, W, 1.3, 61)
    bands = [(560, 40, 0.5), (650, 36, 0.55), (745, 44, 0.6), (850, 50, 0.5)]
    a = np.zeros((H, W))
    for y0, s, op in bands:
        a = np.maximum(a, np.exp(-((yy - y0) / s) ** 2) * op)
    a *= np.clip((tex - 0.25) * 1.6, 0, 1)
    cv.over(blur(a, 3), col)
    return cv.image()

def enso_sprite(mode):
    col = {"dark": "#d8ccb8", "light": "#2d2823"}[mode]
    S, F = 56, 60
    big = 168
    frames = []
    for k in range(F):
        if k < 12 or k >= 48: prog, fade = 1.0, 1.0
        elif k < 18: prog, fade = 1.0, 1 - (k - 11) / 6
        else:
            u = (k - 18) / 29; prog = 1 - (1 - u) ** 2.2; fade = 1.0
        a = enso_alpha(big, prog, seed=11, thick=0.12, rough=0.008) * fade
        img = Image.fromarray((a * 255).astype(np.uint8)).resize((S, S), Image.LANCZOS)
        frames.append(np.asarray(img, float) / 255)
    sheet = np.vstack(frames)
    rgb = np.ones(sheet.shape + (3,)) * hexrgb(col)
    return Image.fromarray(np.dstack([rgb * 255, sheet * 255]).astype(np.uint8), "RGBA")

def seal_mark(mode, S=96):
    """The brand mark: the hanko seal alone, vermilion, on transparency."""
    a, _ = seal_alpha(S, 3)
    col = {"dark": (204, 92, 66), "light": (168, 63, 42)}[mode]
    rgba = np.zeros((S, S, 4), np.uint8)
    rgba[..., 0], rgba[..., 1], rgba[..., 2] = col
    rgba[..., 3] = (np.clip(a, 0, 1) * 255).astype(np.uint8)
    return Image.fromarray(rgba, "RGBA")

if __name__ == "__main__":
    washi(1, "#1d1a17", "#2b2723", "#0e0c0b").save(os.path.join(OUT, "washi-dark.jpg"), quality=86)
    washi(2, "#efe7d6", "#f8f3e8", "#b9ab92").save(os.path.join(OUT, "washi-light.jpg"), quality=86)
    for m in ("dark", "light"):
        landscape(m).save(os.path.join(OUT, f"landscape-{m}.webp"), quality=86, method=6)
        mist(m).save(os.path.join(OUT, f"mist-{m}.webp"), quality=80, method=6)
        seal_mark(m).save(os.path.join(OUT, f"seal-{m}.webp"), lossless=True, method=6)
        enso_sprite(m).save(os.path.join(OUT, f"enso-{m}.webp"), lossless=True, method=6)
    print("pictures written")
