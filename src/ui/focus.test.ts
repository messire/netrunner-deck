import { createRoot } from "solid-js";
import { describe, expect, it } from "vitest";
import { focusSoon } from "./focus";

const ticks = () => {
  const q: (() => void)[] = [];
  return { later: (f: () => void) => { q.push(f); return () => { const i = q.indexOf(f); if (i >= 0) q.splice(i, 1); }; }, run: () => q.splice(0).forEach((f) => f()), get pending() { return q.length; } };
};
const field = () => { const f = { focused: 0, selected: 0, focus() { f.focused++; }, select() { f.selected++; } }; return f; };

describe("focusSoon", () => {
  it("focuses after the tick, reading the element then; `select` selects, `then` follows in the same task", () => {
    const t = ticks();
    let el: ReturnType<typeof field> | undefined;
    const order: string[] = [];
    focusSoon(() => el, { select: true, then: () => order.push(`then:${el?.focused}`) }, t.later);
    el = field();
    expect(el.focused).toBe(0);
    t.run();
    expect([el.focused, el.selected, order]).toEqual([1, 1, ["then:1"]]);
  });
  it("is dropped with the scope that asked for it", () => {
    const t = ticks();
    const el = field();
    createRoot((dispose) => { focusSoon(() => el, {}, t.later); dispose(); });
    expect(t.pending).toBe(0);
    t.run();
    expect(el.focused).toBe(0);
  });
  it("the returned function drops it too (a handler outside any scope)", () => {
    const t = ticks();
    const el = field();
    const cancel = focusSoon(() => el, {}, t.later);
    cancel();
    t.run();
    expect(el.focused).toBe(0);
  });
});
