import { describe, expect, it } from "vitest";
import { placeTip } from "./tipPlace";

const win = { width: 1000, height: 600 }, tip = { width: 300, height: 200 };
const overlaps = (a: { left: number; top: number; width: number; height: number }, at: { left: number; top: number }) =>
  at.left < a.left + a.width && at.left + tip.width > a.left && at.top < a.top + a.height && at.top + tip.height > a.top;

describe("where a tooltip goes (#62)", () => {
  it("takes the wanted side when it fits, else the opposite one", () => {
    expect(placeTip({ left: 700, top: 100, width: 40, height: 40 }, tip, win, "left")).toMatchObject({ side: "left", left: 392, top: 100 });
    expect(placeTip({ left: 100, top: 100, width: 40, height: 40 }, tip, win, "left")).toMatchObject({ side: "right", left: 148 });
  });
  it("never covers its anchor and stays in the window, wherever the anchor is", () => {
    for (let left = 0; left <= 960; left += 120) for (let top = 0; top <= 560; top += 80) {
      const a = { left, top, width: 40, height: 40 };
      const at = placeTip(a, tip, win, "left");
      expect(overlaps(a, at), `${left},${top}`).toBe(false);
      expect(at.left >= 0 && at.top >= 0 && at.left + tip.width <= win.width && at.top + tip.height <= win.height, `${left},${top}`).toBe(true);
    }
  });
});
