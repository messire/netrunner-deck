import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { fillDelay, glitchFrame, GLITCH_LAYERS, GLITCH_RED, GLITCH_YELLOW, litAt, litSegments, litShare, readTokens, segmentCount, segmentWidth, type QuotaTokens } from "./quota";
import { createQuotaGeometry, RESIZE_QUIET_MS } from "./quotaGeometry";
import { createRoot } from "solid-js";
import { effectivePolicy } from "../theme/engine";
import { plain } from "../theme/fixtures/plain";
import { fakeClock } from "../theme/testing";
import { resolveToken } from "../theme/engine";
import type { ThemeVariant, TokenName } from "../theme/contract";
import { netrunner } from "../theme/themes/netrunner";

// The geometry the app uses: ui.css's component variables, which read the theme's tokens
// (Netrunner Dark here), resolved as the browser would.
const css = readFileSync(new URL("./ui.css", import.meta.url), "utf8");
const styleOf = (v: ThemeVariant) => ({
  getPropertyValue: (name: string) => {
    const decl = css.match(new RegExp(`${name}:([^;}]+)`))?.[1] ?? "";
    const ref = decl.match(/^var\(--([a-z0-9-]+)\)$/)?.[1];
    return ref ? resolveToken(v, ref as TokenName) : decl;
  },
});
const t: QuotaTokens = readTokens(styleOf(netrunner.variants.dark!));

const WIDTHS = [70, 100, 150, 200, 250, 300, 400, 500];
const FIGURES = [0, 1, 2, 25, 50, 67, 90, 91, 99, 100];

describe("tokens", () => {
  it("come from the theme through ui.css", () => expect(t).toEqual({ seg: 8, gap: 2, segMin: 6 }));
  it("a missing token is an error, not a silent 0", () => {
    expect(() => readTokens({ getPropertyValue: () => "" })).toThrow(/--ui-quota-seg/);
  });
});

describe("segment count", () => {
  it("is floor((width + gap) / (seg + gap))", () => {
    expect(WIDTHS.map((w) => segmentCount(w, t))).toEqual([7, 10, 15, 20, 25, 30, 40, 50]);
    expect(segmentCount(17.9, t)).toBe(1);
    expect(segmentCount(18, t)).toBe(2);
  });
  it("grows and shrinks one segment at a time as the width moves", () => {
    let last = segmentCount(60, t);
    for (let w = 60; w <= 520; w += 0.25) {
      const n = segmentCount(w, t);
      expect(n - last === 0 || n - last === 1).toBe(true);
      last = n;
    }
  });
  it("keeps every segment at its target width or a little wider, never thin, nothing cut off", () => {
    for (let w = 6; w <= 520; w += 0.5) {
      const n = segmentCount(w, t);
      const s = segmentWidth(w, n, t.gap);
      expect(s).toBeGreaterThanOrEqual(t.segMin);
      if (w >= t.seg) expect(s).toBeGreaterThanOrEqual(t.seg);
      if (n > 1) expect(s).toBeLessThan(t.seg + t.gap + t.seg / (n - 1) + 1e-9);
      expect(n * s + (n - 1) * t.gap).toBeCloseTo(w, 9);
    }
  });
  it("is 0 with no width (hidden, not laid out) and below the smallest segment", () => {
    expect(segmentCount(0, t)).toBe(0);
    expect(segmentCount(-5, t)).toBe(0);
    expect(segmentCount(Number.NaN, t)).toBe(0);
    expect(segmentCount(5.9, t)).toBe(0);
    expect(segmentCount(6, t)).toBe(1);
  });
});

describe("lit segments", () => {
  it("is always a whole number of segments", () => {
    for (let n = 1; n <= 60; n++) for (let pct = 0; pct <= 100; pct += 0.25) {
      const lit = litSegments(pct, n)!;
      expect(Number.isInteger(lit)).toBe(true);
      expect(lit).toBeGreaterThanOrEqual(0);
      expect(lit).toBeLessThanOrEqual(n);
    }
  });
  it("is the nearest whole share of the segments", () => {
    expect(litSegments(25, 20)).toBe(5);
    expect(litSegments(67, 20)).toBe(13); // 13.4
    expect(litSegments(67, 15)).toBe(10); // 10.05
    expect(litSegments(50, 7)).toBe(4); // 3.5 rounds up
    expect(litSegments(90, 10)).toBe(9);
    expect(litSegments(91, 10)).toBe(9);
  });
  it("0 % lights none, 100 % all, at every width", () => {
    for (const w of WIDTHS) {
      const n = segmentCount(w, t);
      expect(litSegments(0, n)).toBe(0);
      expect(litSegments(100, n)).toBe(n);
    }
  });
  it("1 % and 2 % light one segment, 99 % leaves one dark", () => {
    for (const w of WIDTHS) {
      const n = segmentCount(w, t);
      expect(litSegments(1, n)).toBe(1);
      expect(litSegments(2, n)).toBe(1);
      expect(litSegments(99, n)).toBe(n - 1);
    }
  });
  it("no figure is not 0 %", () => {
    expect(litSegments(null, 20)).toBeNull();
    expect(litSegments(Number.NaN, 20)).toBeNull();
    expect(litSegments(0, 20)).toBe(0);
  });
  it("never lights less for more usage", () => {
    for (const w of WIDTHS) {
      const n = segmentCount(w, t);
      let last = 0;
      for (let pct = 0; pct <= 100; pct += 0.5) {
        const lit = litSegments(pct, n)!;
        expect(lit).toBeGreaterThanOrEqual(last);
        last = lit;
      }
    }
  });
  it("is recounted for the width: the same figure, the share closest to it", () => {
    for (const w of WIDTHS) for (const pct of FIGURES.filter((p) => p >= 25 && p <= 91)) {
      const n = segmentCount(w, t);
      expect(Math.abs(litSegments(pct, n)! / n - pct / 100)).toBeLessThanOrEqual(0.5 / n + 1e-9);
    }
  });
  it("out-of-range figures are clamped", () => {
    expect(litSegments(-4, 10)).toBe(0);
    expect(litSegments(130, 10)).toBe(10);
  });
});

describe("lit share (glow, scan)", () => {
  it("ends exactly at the end of the last lit segment", () => {
    const w = 200, n = segmentCount(w, t), s = segmentWidth(w, n, t.gap);
    expect(litShare(13, w, n, t.gap) * w).toBeCloseTo(13 * s + 12 * t.gap, 9);
    expect(litShare(0, w, n, t.gap)).toBe(0);
    expect(litShare(n, w, n, t.gap)).toBe(1);
    expect(litShare(null, w, n, t.gap)).toBe(0);
  });
});

describe("geometry from the theme", () => {
  const nr = readTokens(styleOf(netrunner.variants.dark!));
  const fx = readTokens(styleOf(plain.variants.dark!));
  it("each family gives its own segment sizes", () => {
    expect(nr).toEqual({ seg: 8, gap: 2, segMin: 6 });
    expect(fx).toEqual({ seg: 10, gap: 2, segMin: 6 });
  });

  it("follows the width, one resize at a time, and re-reads the tokens at the same width", () => {
    const c = fakeClock();
    let tokens = nr;
    const g = createRoot(() => createQuotaGeometry(() => tokens, c.clock));
    g.measure(200);
    expect([g.count(), g.resizing()]).toEqual([20, false]); // the first measure is not a resize
    g.measure(200);
    expect(g.resizing()).toBe(false); // same width, same tokens: nothing
    g.measure(150);
    expect([g.count(), g.resizing()]).toEqual([15, true]);
    c.advance(RESIZE_QUIET_MS);
    expect(g.resizing()).toBe(false);

    // Another theme at the same width: the observer would not fire, the engine's hook does.
    tokens = fx;
    g.measure(150);
    expect([g.width(), g.count(), g.resizing()]).toEqual([150, segmentCount(150, fx), true]);
    expect(g.count()).toBe(12);
    c.advance(RESIZE_QUIET_MS);
    tokens = nr;
    g.measure(150);
    expect(g.count()).toBe(15);
    g.measure(0); // hidden: keep what is there
    expect(g.count()).toBe(15);
    g.dispose();
    c.advance(RESIZE_QUIET_MS);
    expect(c.pending()).toBe(0);
  });

  it("a geometry change keeps the figure: the same share, recounted, and no sweep (the bar is resizing)", () => {
    for (const pct of FIGURES) {
      const a = litSegments(pct, segmentCount(150, nr))!, b = litSegments(pct, segmentCount(150, fx))!;
      expect(Math.abs(a / 15 - b / 12)).toBeLessThanOrEqual(0.5 / 12 + 0.5 / 15 + 1e-9);
      if (pct === 0) expect([a, b]).toEqual([0, 0]);
      if (pct === 100) expect([a, b]).toEqual([15, 12]);
    }
  });
});

describe("the fill moves by whole segments", () => {
  it("every frame of a move shows whole segments only, the lit ones from the start, one more (or less) at a time", () => {
    for (const [n, a, b] of [[20, 0, 13], [20, 13, 4], [15, 15, 0], [7, 1, 6], [30, 10, 10]]) {
      let last: number = a;
      for (let t = 0; t <= 160; t += 0.5) {
        const on = litAt(t, n, a, b);
        expect(on.every((x) => typeof x === "boolean")).toBe(true);
        const k = on.filter(Boolean).length;
        // contiguous from the start: a bar, never a hole
        expect(on.slice(0, k).every(Boolean)).toBe(true);
        expect(Math.abs(k - last)).toBeLessThanOrEqual(1);
        expect(b >= a ? k >= last : k <= last).toBe(true);
        last = k;
      }
      expect(last).toBe(b);
    }
  });
  it("each segment waits its turn, the whole move in 150 ms", () => {
    expect([0, 1, 2, 3].map((k) => fillDelay(k, 0, 3))).toEqual([0, 50, 100, 0]);
    expect([0, 1, 2].map((k) => fillDelay(k, 3, 0))).toEqual([100, 50, 0]);
    expect(fillDelay(5, 4, 4)).toBe(0);
  });
});

describe("glitch frames", () => {
  // A seeded generator, so every run checks the same thousands of frames.
  const seeded = (seed: number) => () => ((seed = (seed * 1664525 + 1013904223) >>> 0) / 2 ** 32);
  it("every layer of every frame shows whole lit segments and moves by whole segments", () => {
    const random = seeded(7);
    for (let i = 0; i < 1500; i++) {
      const n = Math.floor(random() * 30);
      const level = random() < 0.5 ? GLITCH_YELLOW : GLITCH_RED;
      const layers = glitchFrame(n, level, random() < 0.5 ? 1 : 0.5, random);
      expect(layers.length).toBe(GLITCH_LAYERS);
      for (const l of layers) {
        if (!l) continue;
        expect(n).toBeGreaterThan(0);
        for (const x of [l.a, l.z, l.shift]) expect(Number.isInteger(x)).toBe(true);
        expect(0 <= l.a && l.a < l.z && l.z <= n).toBe(true);
        expect(l.opacity).toBeGreaterThan(0);
      }
      if (n === 0) expect(layers.every((l) => l === null)).toBe(true);
    }
  });
});

describe("motion policy", () => {
  const ui = css;
  const styles = readFileSync(new URL("../styles/motion.css", import.meta.url), "utf8");
  it("reduced motion stops the bar's glitch and scan; its glow (light, not motion) stays", () => {
    expect(effectivePolicy(netrunner.variants.dark!.motion, true)).toMatchObject({ glitch: false, scan: false, glow: true });
  });
  it("each decorative layer of the bar is switched by its own effect, the segments never", () => {
    expect(styles).toMatch(/:root\[data-fx-scan="off"\] \.ui-q-row:hover \.ui-q-scan/);
    expect(styles).toMatch(/:root\[data-fx-glow="off"\] \.ui-q-glow\{display:none\}/);
    // A bar at rest is a still picture (#246): the only animation of a bar is one pass of the hover's light.
    const moving = (ui + styles).split("}").filter((r) => /\.ui-q-|\.ui-scale/.test(r) && /animation(-name)?:(?!none)/.test(r));
    expect(moving.map((r) => r.trim())).toEqual([".ui-q-row:hover .ui-q-scan{animation:q-scan .35s ease-out 1"]);
    // a segment switches whole (step-start), whatever the effects
    expect(ui).toMatch(/\.ui-scale i\{[^}]*transition:background-color 1ms step-start\}/);
  });
  it("the glow's strength is a token: 0 draws none", () => {
    expect(netrunner.variants.dark!.tokens["quota-glow"]).toBe("1");
    expect(plain.variants.dark!.tokens["quota-glow"]).toBe("0");
    expect(ui).toMatch(/--gb:calc\(7px \* var\(--ui-quota-glow\)\)/);
  });
});
