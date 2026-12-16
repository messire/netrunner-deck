import { createRoot } from "solid-js";
import { describe, expect, it } from "vitest";
import { createArmed, type Timers } from "./armed";

/** Timers run by hand; `live` counts the ones still pending. */
const fakeTimers = () => {
  const live = new Map<number, () => void>();
  let id = 0;
  const t: Timers & { live: typeof live; run: () => void } = {
    live,
    set: (f) => { live.set(++id, f); return id; },
    clear: (x) => { live.delete(x as number); },
    run: () => { const fs = [...live.values()]; live.clear(); fs.forEach((f) => f()); },
  };
  return t;
};

describe("two-step confirm", () => {
  it("first press arms, second press fires once and disarms", () => {
    createRoot((dispose) => {
      const a = createArmed<string>();
      let fired = 0;
      a.press("del", () => fired++);
      expect([a.armed(), fired]).toEqual(["del", 0]);
      a.press("del", () => fired++);
      expect([a.armed(), fired]).toEqual([null, 1]);
      dispose();
    });
  });
  it("pressing another action re-arms instead of firing", () => {
    createRoot((dispose) => {
      const a = createArmed<string>();
      let fired = 0;
      a.press("a", () => fired++);
      a.press("b", () => fired++);
      expect([a.armed(), fired, a.is("b"), a.is("a")]).toEqual(["b", 0, true, false]);
      dispose();
    });
  });
  it("with a timeout it disarms by itself; re-arming restarts the wait, one timer at a time", () => {
    createRoot((dispose) => {
      const t = fakeTimers();
      const a = createArmed<number>({ timeoutMs: 3000 }, t);
      a.arm(1);
      a.arm(2);
      expect(t.live.size).toBe(1);
      t.run();
      expect(a.armed()).toBeNull();
      dispose();
    });
  });
  it("disarm (Esc, blur) cancels the pending timer", () => {
    createRoot((dispose) => {
      const t = fakeTimers();
      const a = createArmed<number>({ timeoutMs: 3000 }, t);
      a.arm(1);
      a.disarm();
      expect([a.armed(), t.live.size]).toEqual([null, 0]);
      dispose();
    });
  });
  it("disposing the owner clears the timer: nothing fires after the screen is gone", () => {
    const t = fakeTimers();
    createRoot((dispose) => {
      const a = createArmed<number>({ timeoutMs: 3000 }, t);
      a.arm(1);
      expect(t.live.size).toBe(1);
      dispose();
    });
    expect(t.live.size).toBe(0);
  });
  it("without a timeout no timer is set", () => {
    createRoot((dispose) => {
      const t = fakeTimers();
      const a = createArmed<string>({}, t);
      a.arm("x");
      expect(t.live.size).toBe(0);
      dispose();
    });
  });
});

describe("the confirm button", () => {
  /** A hand-run "next tick". */
  const ticks = () => {
    const q: (() => void)[] = [];
    return { later: (f: () => void) => { q.push(f); return () => { const i = q.indexOf(f); if (i >= 0) q.splice(i, 1); }; }, run: () => q.splice(0).forEach((f) => f()), get pending() { return q.length; } };
  };
  const button = () => { const b = { focused: 0, focus() { b.focused++; } }; return b; };
  it("takes the focus once it is in place, and focus leaving it disarms", () => {
    const t = ticks();
    createRoot((dispose) => {
      const a = createArmed<string>({}, fakeTimers(), t.later);
      a.arm("rm");
      const b = button();
      createRoot(() => a.confirm({ takeFocus: true }).ref?.(b));
      expect(b.focused).toBe(0);
      t.run();
      expect(b.focused).toBe(1);
      a.confirm({ takeFocus: true }).onBlur();
      expect(a.armed()).toBeNull();
      dispose();
    });
  });
  it("a button that goes before the tick is not focused (its pending focus is dropped)", () => {
    const t = ticks();
    createRoot((dispose) => {
      const a = createArmed<string>({}, fakeTimers(), t.later);
      const b = button();
      createRoot((gone) => { a.confirm({ takeFocus: true }).ref?.(b); gone(); });
      expect(t.pending).toBe(0);
      t.run();
      expect(b.focused).toBe(0);
      dispose();
    });
  });
  it("without takeFocus (one button for both steps) it only disarms on blur", () => {
    createRoot((dispose) => {
      const a = createArmed<string>();
      const c = a.confirm();
      expect(c.ref).toBeUndefined();
      a.arm("x");
      c.onBlur();
      expect(a.armed()).toBeNull();
      dispose();
    });
  });
});
