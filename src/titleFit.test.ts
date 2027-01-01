import { describe, expect, it } from "vitest";
import { fitSections } from "./titleFit";

const size = { tabs: [150, 100, 100, 100, 120], notes: [60, 0, 20, 20, 0], more: 40 };

describe("fitSections", () => {
  it("shows everything while there is room", () => {
    expect(fitSections(670, size, 0)).toEqual({ notes: true, shown: [true, true, true, true, true] });
  });
  it("drops the secondary texts before any section", () => {
    expect(fitSections(669, size, 0)).toEqual({ notes: false, shown: [true, true, true, true, true] });
    expect(fitSections(570, size, 4).shown).toEqual([true, true, true, true, true]);
  });
  it("puts the last sections into the menu, with room for its button", () => {
    expect(fitSections(569, size, 0).shown).toEqual([true, true, true, true, false]);
    expect(fitSections(489, size, 0).shown).toEqual([true, true, true, false, false]);
  });
  it("keeps the active section in the bar, wherever it stands in the order", () => {
    expect(fitSections(450, size, 4).shown).toEqual([true, true, false, false, true]);
    expect(fitSections(10, size, 3).shown).toEqual([false, false, false, true, false]);
  });
  it("does not let a short section overtake a long one", () => {
    expect(fitSections(300, { tabs: [50, 300, 20], notes: [0, 0, 0], more: 40 }, 0).shown).toEqual([true, false, false]);
  });
  it("gives one answer for one room, whatever was shown before", () => {
    for (let room = 0; room < 800; room += 7) for (let a = 0; a < 5; a++) {
      const f = fitSections(room, size, a);
      expect(f.shown[a]).toBe(true);
      const used = size.tabs.reduce((n, w, i) => n + (f.shown[i] ? w : 0), 0) + (f.shown.includes(false) ? size.more : 0);
      if (f.shown.filter(Boolean).length > 1) expect(used).toBeLessThanOrEqual(room);
    }
  });
});
