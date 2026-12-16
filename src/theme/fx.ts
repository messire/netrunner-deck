/**
 * Decorative effects in JS (docs/theming.md › Effects and motion).
 *
 * An effect that draws from JS (Glitch, QuotaBar bursts, the agents' entrance, …) owns
 * its timers through one `FxTimers` scope and runs inside `whileOn(on, start)`: while
 * `on()` is true (usually `effectOn("glitch")` from the engine, so the theme has the
 * effect and, if it moves, reduced motion is off), `start` runs once with a fresh scope;
 * the moment `on()` turns false — or the component goes — every timer and frame of that
 * scope is cancelled and `start`'s own stop function puts the element back as it would
 * be without the effect (no inline transform, clip or opacity left behind). When it
 * turns true again, `start` runs again with a new, empty scope: nothing is doubled.
 *
 * Functional timers (polling, data, focus) never go through this.
 */
import { createEffect, createMemo, createRenderEffect, onCleanup, untrack, type Accessor } from "solid-js";

/** The scheduling a decorative effect may use; tests give a fake one. */
export interface Clock {
  setTimeout(fn: () => void, ms: number): number;
  clearTimeout(id: number): void;
  requestAnimationFrame(fn: (t: number) => void): number;
  cancelAnimationFrame(id: number): void;
}

export const windowClock: Clock = {
  setTimeout: (fn, ms) => window.setTimeout(fn, ms),
  clearTimeout: (id) => window.clearTimeout(id),
  requestAnimationFrame: (fn) => window.requestAnimationFrame(fn),
  cancelAnimationFrame: (id) => window.cancelAnimationFrame(id),
};

/** The timers and frames of one effect: cleared together, each forgotten once it has run. */
export interface FxTimers {
  later(fn: () => void, ms: number): number;
  frame(fn: (t: number) => void): number;
  /** Cancels everything still pending. */
  clear(): void;
  /** Pending timers and frames. */
  readonly size: number;
}

export function fxTimers(clock: Clock = windowClock): FxTimers {
  const timers = new Set<number>();
  const frames = new Set<number>();
  return {
    later(fn, ms) {
      const id = clock.setTimeout(() => { timers.delete(id); fn(); }, Math.max(0, ms));
      timers.add(id);
      return id;
    },
    frame(fn) {
      const id = clock.requestAnimationFrame((t) => { frames.delete(id); fn(t); });
      frames.add(id);
      return id;
    },
    clear() {
      for (const id of timers) clock.clearTimeout(id);
      for (const id of frames) clock.cancelAnimationFrame(id);
      timers.clear();
      frames.clear();
    },
    get size() { return timers.size + frames.size; },
  };
}

/**
 * Runs `start(timers)` while `on()` is true; when it turns false (or the owner is
 * disposed) cancels those timers and calls the stop function `start` returned. Must be
 * called inside a reactive owner (a component or createRoot).
 */
export function whileOn(on: Accessor<boolean>, start: (t: FxTimers) => void | (() => void), clock: Clock = windowClock, opts: { immediate?: boolean } = {}): void {
  // immediate: start during render (as the effect did before it was gated), not after it
  // Only a change of the answer counts (an effect switching, not any signal on() reads).
  const v = createMemo(on);
  (opts.immediate ? createRenderEffect : createEffect)(() => {
    if (!v()) return;
    const t = fxTimers(clock);
    const stop = untrack(() => start(t));
    onCleanup(() => { t.clear(); stop?.(); });
  });
}
