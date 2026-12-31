import { describe, expect, it } from "vitest";
import type { WindowReport } from "./health-rpc";
import { watchWindow, type LagClock } from "./windowLag";

/** A window whose clock, frames and visibility the test moves. */
function bench() {
  let now = 0, hidden = false, tick: (() => void) | null = null, onHidden: (() => void) | null = null, frames = 0;
  let frame: (() => void) | null = null;
  const told: WindowReport[] = [];
  const clock: LagClock = {
    now: () => now,
    setInterval: (fn) => { tick = fn; return 1; }, clearInterval: () => { tick = null; },
    requestAnimationFrame: (fn) => { frames++; frame = fn; return frames; }, cancelAnimationFrame: () => { frame = null; },
    afterPaint: (fn) => fn(),
    hidden: () => hidden, onHidden: (fn) => { onHidden = fn; return () => { onHidden = null; }; },
  };
  const stop = watchWindow((r) => told.push(r), clock);
  return {
    told, stop, frames: () => frames, on: () => !!tick || !!onHidden || !!frame,
    /** `n` ticks, each `late` ms late, frames drawn after `paint` ms. */
    run: (n: number, late = 0, paint = 10) => { for (let i = 0; i < n; i++) { now += 500 + late; tick?.(); if (frame) { const f = frame; frame = null; now += paint; f(); now -= paint; } } },
    hide: (is: boolean) => { hidden = is; onHidden?.(); },
  };
}

describe("the window's own lateness", () => {
  it("tells the worst of each 5 s, and a quiet window is 0, not unknown", () => {
    const b = bench();
    b.run(10);
    expect(b.told).toEqual([{ lagMs: 0, paintMs: 10, hidden: false }]);
    b.run(4);
    b.run(1, 1900, 340);
    b.run(5);
    expect(b.told[1]).toEqual({ lagMs: 1900, paintMs: 340, hidden: false });
  });
  it("asks for a picture once a second at most", () => {
    const b = bench();
    b.run(20);
    expect(b.frames()).toBeLessThanOrEqual(10);
  });
  it("hidden, it measures nothing and says so with null", () => {
    const b = bench();
    b.run(10);
    b.hide(true);
    const before = b.frames();
    b.run(5, 500);
    expect([b.told[1], b.frames()]).toEqual([{ lagMs: null, paintMs: null, hidden: true }, before]);
    b.hide(false);
    b.run(10);
    expect(b.told.at(-1)).toMatchObject({ hidden: false, lagMs: null });
    b.run(10);
    expect(b.told.at(-1)).toMatchObject({ hidden: false, lagMs: 0 });
  });
  it("a computer that slept is not a window that hung", () => {
    const b = bench();
    b.run(1, 3_600_000);
    b.run(10);
    expect(b.told.some((r) => (r.lagMs ?? 0) > 1000)).toBe(false);
  });
  it("leaves nothing behind", () => {
    const b = bench();
    b.run(3);
    b.stop();
    expect(b.on()).toBe(false);
  });
});
