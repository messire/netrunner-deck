import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { litSegments, litShare, readTokens, segmentCount, segmentWidth, type QuotaTokens } from "./quota";

// The geometry the app uses: the tokens as ui.css declares them.
const css = readFileSync(new URL("./ui.css", import.meta.url), "utf8");
const t: QuotaTokens = readTokens({
  getPropertyValue: (name: string) => css.match(new RegExp(`${name}:([^;}]+)`))?.[1] ?? "",
});

const WIDTHS = [70, 100, 150, 200, 250, 300, 400, 500];
const FIGURES = [0, 1, 2, 25, 50, 67, 90, 91, 99, 100];

describe("tokens", () => {
  it("come from ui.css", () => expect(t).toEqual({ seg: 8, gap: 2, segMin: 6 }));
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
