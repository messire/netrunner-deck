import { describe, expect, it } from "vitest";
import { listenOutsidePress } from "./outside";

/** A window stand-in that keeps its listeners, so a test can press and count. */
const fakeWindow = () => {
  const live = new Map<unknown, unknown[]>();
  return {
    live,
    addEventListener: (...a: unknown[]) => { live.set(a[1], a); },
    removeEventListener: (_: string, h: unknown) => { live.delete(h); },
    press: (target: unknown) => { for (const [h] of [...live.values()].map((a) => [a[1]])) (h as (e: { target: unknown }) => void)({ target }); },
  };
};

describe("outside press", () => {
  it("closes on a press outside, not inside; one press, one close", () => {
    const w = fakeWindow();
    let closed = 0;
    const inside = { in: true }, outside = { in: false };
    listenOutsidePress(w as never, (t) => (t as unknown as { in: boolean }).in, () => closed++);
    const [type, , capture] = [...w.live.values()][0];
    expect([type, capture]).toEqual(["mousedown", true]);
    w.press(inside);
    expect(closed).toBe(0);
    w.press(outside);
    expect(closed).toBe(1);
  });
  it("the returned function removes the listener it added", () => {
    const w = fakeWindow();
    const off = listenOutsidePress(w as never, () => false, () => {});
    expect(w.live.size).toBe(1);
    off();
    expect(w.live.size).toBe(0);
  });
});
