/**
 * The staged entrance of a new row (AgentsPanel): an empty line, its edge blinking, a bar
 * running across, "Initializing...", then the row opens. Rows that arrive together come one
 * after another. It is the theme's `reveal` effect: without it (another theme, reduced
 * motion) a new row is simply there, and turning it off mid-way cancels every queued step
 * and shows every waiting row at once.
 */
import { createEffect, on, onCleanup, untrack, type Accessor } from "solid-js";
import { fxTimers, windowClock, type Clock } from "../theme/fx";

export type EntrancePhase = "wait" | "init" | "reveal";
export const INIT_MS = 1900;
export const REVEAL_MS = 500;
/** Rows started together come in one after another, this far apart. */
export const STAGGER_MS = 650;

export function createEntrance(o: { on: Accessor<boolean>; set: (key: string, phase: EntrancePhase | null) => void; clock?: Clock }) {
  const t = fxTimers(o.clock ?? windowClock);
  const pending = new Set<string>();
  let nextStart = 0;
  createEffect(on(o.on, (v) => {
    if (v) return;
    t.clear();
    nextStart = 0;
    for (const k of pending) o.set(k, null);
    pending.clear();
  }, { defer: true }));
  onCleanup(() => t.clear());
  return {
    /** A row that appeared at `now` (ms): plays its entrance if the effect is on. */
    enter(key: string, now: number) {
      if (!untrack(o.on)) return;
      const start = Math.max(now, nextStart);
      nextStart = start + STAGGER_MS;
      pending.add(key);
      o.set(key, "wait");
      t.later(() => o.set(key, "init"), start - now);
      t.later(() => o.set(key, "reveal"), start - now + INIT_MS);
      t.later(() => { pending.delete(key); o.set(key, null); }, start - now + INIT_MS + REVEAL_MS);
    },
    /** Steps still queued. */
    pending: () => t.size,
  };
}
