/**
 * How late Deck's own window is (#169): a timer of 500 ms that measures its own
 * lateness, and once a second how long a picture takes from being asked for
 * until it was drawn. The worst of each 5 s is told to the Rust side. While the
 * window is hidden its timers are slowed down on purpose: then nothing is
 * measured and `null` is told, never 0.
 */
import type { WindowReport } from "./health-rpc";

export interface LagClock {
  now(): number;
  setInterval(fn: () => void, ms: number): number;
  clearInterval(id: number): void;
  requestAnimationFrame(fn: () => void): number;
  cancelAnimationFrame(id: number): void;
  /** Runs `fn` once the frame that is being made has been drawn. */
  afterPaint(fn: () => void): void;
  hidden(): boolean;
  onHidden(fn: () => void): () => void;
}
const EVERY = 500, FRAME = 1000, REPORT = 5000;
/** Later than this the computer slept: nobody waited for the window. */
const SLEPT = 60_000;

export const windowLagClock = (): LagClock => ({
  now: () => performance.now(),
  setInterval: (fn, ms) => window.setInterval(fn, ms),
  clearInterval: (id) => window.clearInterval(id),
  requestAnimationFrame: (fn) => window.requestAnimationFrame(fn),
  cancelAnimationFrame: (id) => window.cancelAnimationFrame(id),
  // A message comes after the frame's own work; a timer could be held back.
  afterPaint: (fn) => { const c = new MessageChannel(); c.port1.onmessage = () => { c.port1.close(); fn(); }; c.port2.postMessage(0); },
  hidden: () => document.hidden,
  onHidden: (fn) => { document.addEventListener("visibilitychange", fn); return () => document.removeEventListener("visibilitychange", fn); },
});

/** Measures until the returned function is called. */
export function watchWindow(tell: (r: WindowReport) => void, c: LagClock = windowLagClock()): () => void {
  let last = c.now(), told = last, asked = -Infinity;
  let lag: number | null = null, paint: number | null = null;
  let frame: number | null = null, over = false;
  /** Whether the window was hidden for any part of the time since the last report. */
  let away = c.hidden();
  const worst = (a: number | null, b: number) => Math.max(a ?? 0, Math.round(b));
  const forget = () => { lag = paint = null; if (frame !== null) c.cancelAnimationFrame(frame); frame = null; };

  const probe = (at: number) => {
    asked = at;
    const mine = (frame = c.requestAnimationFrame(() => c.afterPaint(() => {
      if (over || frame !== mine) return;
      frame = null;
      const took = c.now() - at;
      if (took < SLEPT) paint = worst(paint, took);
    })));
  };
  const tick = () => {
    const at = c.now(), late = at - last - EVERY;
    last = at;
    if (c.hidden()) away = true;
    else if (!away) {
      if (late < SLEPT) lag = worst(lag, Math.max(0, late));
      if (frame === null && at - asked >= FRAME) probe(at);
    }
    if (at - told < REPORT - EVERY / 2) return;
    told = at;
    const hidden = c.hidden();
    tell({ lagMs: hidden ? null : lag, paintMs: hidden ? null : paint, hidden });
    lag = paint = null;
    away = hidden;
  };
  const id = c.setInterval(tick, EVERY);
  // Its timers ran slow until now, or will from now on: what they showed is not the window's fault.
  const off = c.onHidden(() => { forget(); away = true; last = c.now(); });
  return () => { over = true; c.clearInterval(id); off(); forget(); };
}
