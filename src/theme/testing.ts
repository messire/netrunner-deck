/** Test helpers for effects (not used by the app). */
import type { Clock } from "./fx";

/** A clock that runs only when told to, and counts what was ever scheduled and cleared. */
export function fakeClock() {
  let now = 0, seq = 0;
  const due = new Map<number, { at: number; fn: (t: number) => void }>();
  const stats = { scheduled: 0, cleared: 0, ran: 0 };
  const add = (fn: (t: number) => void, ms: number) => { const id = ++seq; due.set(id, { at: now + Math.max(0, ms), fn }); stats.scheduled++; return id; };
  const drop = (id: number) => { if (due.delete(id)) stats.cleared++; };
  const clock: Clock = {
    setTimeout: (fn, ms) => add(() => fn(), ms),
    clearTimeout: drop,
    requestAnimationFrame: (fn) => add(fn, 16),
    cancelAnimationFrame: drop,
  };
  const advance = (ms: number) => {
    const end = now + ms;
    for (;;) {
      const next = [...due.entries()].sort((a, b) => a[1].at - b[1].at || a[0] - b[0])[0];
      if (!next || next[1].at > end) break;
      due.delete(next[0]);
      now = next[1].at;
      stats.ran++;
      next[1].fn(now);
    }
    now = end;
  };
  return { clock, advance, stats, pending: () => due.size, now: () => now };
}
