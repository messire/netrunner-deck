"""Brush geometry for the Zen theme's masks and strokes (ZEN-01 #26).

Deterministic: every shape comes from a fixed seed, so the files are reproducible and
nothing is random at run time. A stroke is a bundle of bristle strips: each strip is a
band of the stroke's width with its own start, end and ragged edges; where strips overlap
the ink is full, where a strip ends early the dry brush shows paper between the others.
"""
import math, random

def noise1d(rng, n_oct=4, base=1.0):
    """A smooth 1-D noise function on [0,1]: a sum of sines with fixed random phases."""
    parts = [(base * (2 ** o), rng.uniform(0, 2 * math.pi), 0.5 ** o) for o in range(n_oct)]
    norm = sum(a for _, _, a in parts)
    return lambda t: sum(a * math.sin(2 * math.pi * f * t + ph) for f, ph, a in parts) / norm

def fmt(v):
    s = f"{v:.2f}".rstrip("0").rstrip(".")
    return s if s not in ("-0", "") else "0"

def poly_path(pts):
    return "M" + "L".join(f"{fmt(x)} {fmt(y)}" for x, y in pts) + "Z"

def stroke(seed, w=400.0, h=40.0, strips=14, entry=0.05, tail=0.18, dry=0.5, bend=0.0, rough=0.08,
           taper_in=0.35, taper_out=0.6, n=90, fill_lo=0.72, fill_hi=1.0, swell=0.12):
    """A horizontal brush stroke across a w×h box. Returns [(path, opacity)].

    entry / tail: how much of the length the strips' starts / ends vary over (a dry, split tail
    when `tail` is long); dry: share of strips that end early; bend: the centre line's arc (in h);
    rough: edge raggedness (in h); taper_in / taper_out: how thin the stroke gets at its ends.
    """
    rng = random.Random(seed)
    centre = noise1d(rng, 3, 0.6)
    width = noise1d(rng, 3, 1.2)
    out = []
    for i in range(strips):
        # the strip's band across the stroke (0 = top edge, 1 = bottom), overlapping its neighbours
        c = (i + 0.5) / strips
        half = (0.5 / strips) * rng.uniform(1.6, 2.6)
        t0 = rng.uniform(0, entry)
        early = rng.random() < dry
        t1 = 1 - (rng.uniform(0.25, 1.0) * tail if early else rng.uniform(0, tail * 0.25))
        et, eb = noise1d(rng, 4, 3.0), noise1d(rng, 4, 3.0)
        top, bot = [], []
        for k in range(n + 1):
            t = t0 + (t1 - t0) * k / n
            # pressure: rises fast at the entry, holds with a swell, lifts off at the end
            rise = min(1.0, (t - t0) / max(1e-3, 0.06)) ** 0.6
            fall = min(1.0, (t1 - t) / max(1e-3, 0.22)) ** 0.8
            press = (1 - taper_in) + taper_in * rise
            press *= (1 - taper_out) + taper_out * fall
            press *= 1 + swell * width(t)
            y0 = h / 2 + bend * h * (4 * t * (1 - t) - 0.5) + 0.08 * h * centre(t)
            span = h * 0.92 * press
            yc = y0 + (c - 0.5) * span
            hh = half * span
            x = w * t
            top.append((x, yc - hh + rough * h * et(t)))
            bot.append((x, yc + hh + rough * h * eb(t)))
        out.append((poly_path(top + bot[::-1]), rng.uniform(fill_lo, fill_hi)))
    return out

def svg(paths, w, h, fill="#fff", extra=""):
    body = "".join(f'<path d="{d}" fill-opacity="{fmt(o)}"/>' if o < 0.999 else f'<path d="{d}"/>' for d, o in paths)
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {fmt(w)} {fmt(h)}" preserveAspectRatio="none">'
            f'<g fill="{fill}"{extra}>{body}</g></svg>')

def blob(seed, r=9.0, cx=10.0, cy=10.0, n=48, rough=0.16, lobes=2):
    """An ink dot: a round blot with a soft, uneven rim and one or two satellite lobes."""
    rng = random.Random(seed)
    rad = noise1d(rng, 4, 2.0)
    out = []
    pts = []
    for k in range(n):
        a = 2 * math.pi * k / n
        rr = r * (1 + rough * rad(k / n))
        pts.append((cx + rr * math.cos(a), cy + rr * math.sin(a) * 0.94))
    out.append((poly_path(pts), 1.0))
    for j in range(lobes):
        a = rng.uniform(0, 2 * math.pi); d = r * rng.uniform(0.35, 0.55); rr = r * rng.uniform(0.45, 0.6)
        lx, ly = cx + d * math.cos(a), cy + d * math.sin(a)
        rad2 = noise1d(rng, 3, 2.0)
        out.append((poly_path([(lx + rr * (1 + rough * rad2(k / n)) * math.cos(2 * math.pi * k / n),
                                 ly + rr * (1 + rough * rad2(k / n)) * math.sin(2 * math.pi * k / n)) for k in range(n)]), 0.85))
    return out

def rotate(paths, w, h):
    """Turns a horizontal stroke in a w×h box into a vertical one in an h×w box."""
    import re
    def swap(d):
        return re.sub(r"(-?[\d.]+) (-?[\d.]+)", lambda m: f"{m.group(2)} {m.group(1)}", d)
    return [(swap(d), o) for d, o in paths]

def broken(seed, w=1000.0, h=10.0, pieces=4, gap=0.05, **kw):
    """A long stroke laid in a few pieces with breaks between them (a panel's edge)."""
    rng = random.Random(seed)
    cuts = sorted(rng.uniform(0.12, 0.88) for _ in range(pieces - 1))
    bounds, x = [], 0.0
    for c in cuts + [1.0]:
        g = gap * rng.uniform(0.5, 1.4)
        bounds.append((x, max(x + 0.04, c - (g if c < 1 else 0))))
        x = c
    out = []
    for i, (a, b) in enumerate(bounds):
        part = stroke(seed * 31 + i, w=(b - a) * w, h=h, **kw)
        dx = a * w
        import re
        out += [(re.sub(r"(-?[\d.]+) (-?[\d.]+)", lambda m: f"{fmt(float(m.group(1)) + dx)} {m.group(2)}", d), o) for d, o in part]
    return out

def fmt1(v):
    s = f"{v:.1f}".rstrip("0").rstrip(".")
    return s if s not in ("-0", "") else "0"

def ring(pts):
    return "M" + "L".join(f"{fmt1(x)} {fmt1(y)}" for x, y in pts) + "Z"

def stroke2(seed, w=400.0, h=40.0, n=60, bend=0.0, rough=0.06, wobble=0.06, taper_in=0.3, taper_out=0.7,
            in_len=0.06, out_len=0.25, swell=0.1, holes=8, hole_from=0.35, hole_len=(0.08, 0.3), hole_w=(0.02, 0.06),
            edge_holes=4, halo=0.0, halo_rough=0.12, body=1.0, start=0.0, end=1.0):
    """A horizontal brush stroke as one outline with dry-brush gaps cut out of it (even-odd).

    The outline: a pressure profile (quick rise over `in_len`, lift over `out_len`, thinning to
    `taper_in` / `taper_out`), a gentle arc (`bend`), a wandering centre (`wobble`) and ragged
    edges (`rough`), all in units of h. Gaps: `holes` slivers in the body after `hole_from`, and
    `edge_holes` long ones close to an edge, in band coordinates so they always stay inside.
    `halo` adds a paler, rougher bleed round the stroke (its opacity). Returns [(path, opacity)].
    """
    rng = random.Random(seed)
    centre = noise1d(rng, 3, 0.7)
    thick = noise1d(rng, 3, 1.3)
    et, eb = noise1d(rng, 5, 2.5), noise1d(rng, 5, 2.5)
    ht, hb = noise1d(rng, 5, 4.0), noise1d(rng, 5, 4.0)
    def band(t):
        u = (t - start) / (end - start)
        rise = min(1.0, max(0.0, u) / in_len) ** 0.55
        fall = min(1.0, max(0.0, 1 - u) / out_len) ** 0.9
        press = ((1 - taper_in) + taper_in * rise) * ((1 - taper_out) + taper_out * fall) * (1 + swell * thick(u))
        yc = h / 2 + bend * h * (4 * u * (1 - u) - 0.5) + wobble * h * centre(u)
        half = h * 0.46 * press
        return yc, half
    ts = [start + (end - start) * k / n for k in range(n + 1)]
    top, bot, htop, hbot = [], [], [], []
    for t in ts:
        yc, half = band(t)
        x = w * t
        top.append((x, yc - half + rough * h * et(t)))
        bot.append((x, yc + half + rough * h * eb(t)))
        if halo:
            htop.append((x, yc - half * 1.08 - abs(halo_rough * h * ht(t))))
            hbot.append((x, yc + half * 1.08 + abs(halo_rough * h * hb(t))))
    paths = [ring(top + bot[::-1])]
    def sliver(t0, t1, c, hw):
        m = 14
        up, dn = [], []
        for k in range(m + 1):
            t = t0 + (t1 - t0) * k / m
            yc, half = band(t)
            s = math.sin(math.pi * k / m) ** 0.7
            y = yc + (c - 0.5) * 2 * half * 0.9
            hh = hw * 2 * half * s + 0.02
            up.append((w * t, y - hh)); dn.append((w * t, y + hh))
        return ring(up + dn[::-1])
    span = end - start
    for _ in range(holes):
        t0 = start + span * rng.uniform(hole_from, 0.93)
        t1 = min(start + span * 0.985, t0 + span * rng.uniform(*hole_len))
        paths.append(sliver(t0, t1, rng.uniform(0.18, 0.82), rng.uniform(*hole_w)))
    for _ in range(edge_holes):
        t0 = start + span * rng.uniform(0.05, 0.7)
        t1 = min(start + span * 0.985, t0 + span * rng.uniform(0.15, 0.45))
        c = rng.choice([rng.uniform(0.06, 0.14), rng.uniform(0.86, 0.94)])
        paths.append(sliver(t0, t1, c, rng.uniform(0.015, 0.035)))
    out = []
    if halo:
        out.append((ring(htop + hbot[::-1]), halo))
    out.append(("".join(paths), body))
    return out

def svg2(paths, w, h, fill="#fff"):
    body = "".join((f'<path d="{d}" fill-opacity="{fmt(o)}"/>' if o < 0.999 else f'<path d="{d}"/>') for d, o in paths)
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {fmt(w)} {fmt(h)}" preserveAspectRatio="none">'
            f'<g fill="{fill}" fill-rule="evenodd">{body}</g></svg>')

def shift(paths, dx=0.0, dy=0.0):
    import re
    return [(re.sub(r"(-?[\d.]+) (-?[\d.]+)", lambda m: f"{fmt1(float(m.group(1)) + dx)} {fmt1(float(m.group(2)) + dy)}", d), o) for d, o in paths]

def swap_xy(paths):
    import re
    return [(re.sub(r"(-?[\d.]+) (-?[\d.]+)", lambda m: f"{m.group(2)} {m.group(1)}", d), o) for d, o in paths]
