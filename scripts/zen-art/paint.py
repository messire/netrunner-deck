"""Paints the Zen theme's pictures (ZEN-01 #26) with numpy and Pillow, from fixed seeds:

  washi-{dark,light}.jpg       tileable rice-paper ground for the side and main panels
  enso-{dark,light}.webp       the working glyph: 60 frames of an ensō being drawn (56×56 each)
  seal-{dark,light}.webp       the brand mark

    python3 scripts/zen-art/paint.py

Nothing here is traced or sampled from another picture: uneven edges are midpoint displacement,
textures filtered noise, the ensō a brush mark laid along a curve.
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

# ---------------------------------------------------------------- the ensō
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

# ---------------------------------------------------------------- the seal and the working glyph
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
        seal_mark(m).save(os.path.join(OUT, f"seal-{m}.webp"), lossless=True, method=6)
        enso_sprite(m).save(os.path.join(OUT, f"enso-{m}.webp"), lossless=True, method=6)
    print("pictures written")
