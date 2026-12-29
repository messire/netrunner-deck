import { describe, expect, it } from "vitest";
import { CHAT_MIN, STRIP, constructsClosed, daemonsOf, daemonsShown, dockOf, liesOver, pressedOutside, setDaemons, shownDock, togglePin, toggleTab } from "./dock";

describe("the right strip (#74)", () => {
  it("a Deck from before the strip keeps QUICKHACKS as it stood", () => {
    expect(dockOf(null, false)).toEqual({ open: "quickhacks", pinned: { quickhacks: true, constructs: false, tasks: false } });
    expect(dockOf(null, true).open).toBeNull();
    expect(dockOf("not json", false).open).toBe("quickhacks");
    expect(dockOf('{"open":"other","pinned":{"constructs":true}}', false)).toEqual({ open: null, pinned: { quickhacks: false, constructs: true, tasks: false } });
  });
  it("a panel whose tab is not there is closed, and its saved state stays (#142)", () => {
    const d = toggleTab(dockOf(null, true), "tasks");
    expect(shownDock(d, ["quickhacks", "constructs"]).open).toBeNull();
    expect(shownDock(d, ["quickhacks", "constructs", "tasks"])).toBe(d);
    expect(dockOf(JSON.stringify(d), true).open).toBe("tasks");
  });
  it("one panel at a time; the same tab again closes it", () => {
    const d = toggleTab(dockOf(null, false), "constructs");
    expect(d.open).toBe("constructs");
    expect(toggleTab(d, "constructs").open).toBeNull();
    expect(d.pinned.quickhacks).toBe(true);
  });
  it("a press outside closes it unless pinned; over the chat it always gives way and keeps its pin", () => {
    const d = toggleTab(dockOf(null, true), "constructs");
    expect(pressedOutside(d, false).open).toBeNull();
    const pinned = togglePin(d, "constructs");
    expect(pressedOutside(pinned, false)).toBe(pinned);
    expect(pressedOutside(pinned, true)).toEqual({ ...pinned, open: null });
  });
  it("lies over the chat when too little is left for it", () => {
    expect(liesOver(1920, 320, 320, 340)).toBe(false);
    expect(liesOver(1280, 320, 320, 0)).toBe(false);
    expect(liesOver(1280, 320, 320, 340)).toBe(true);
    // 1280 with DAEMONS and CONSTRUCTS both pinned: DAEMONS stay, CONSTRUCTS lie over the chat and give way to a press outside.
    const both = togglePin(toggleTab(dockOf(null, true), "constructs"), "constructs");
    expect(daemonsShown({ ...daemonsOf(null, null), pinned: true }, "a", both.open === "constructs")).toBe(true);
    expect(pressedOutside(both, true)).toMatchObject({ open: null, pinned: { constructs: true } });
    expect(liesOver(320 + STRIP + 320 + CHAT_MIN, 320, 320, 0)).toBe(false);
  });
});

describe("DAEMONS beside CONSTRUCTS", () => {
  const open = daemonsOf(null, null);
  it("gives way while CONSTRUCTS is open and comes back", () => {
    expect([daemonsShown(open, "a", false), daemonsShown(open, "a", true)]).toEqual([true, false]);
    expect(daemonsShown(constructsClosed(open), "a", false)).toBe(true);
  });
  it("a closed one is not opened by it", () => {
    const shut = setDaemons(open, "a", false, false);
    expect(daemonsShown(shut, "a", true)).toBe(false);
    expect(daemonsShown(constructsClosed(shut), "a", false)).toBe(false);
  });
  it("what the user does meanwhile holds, also afterwards", () => {
    const shown = setDaemons(open, "a", true, true);
    expect(daemonsShown(shown, "a", true)).toBe(true);
    const hidden = setDaemons(shown, "a", false, true);
    expect(daemonsShown(constructsClosed(hidden), "a", false)).toBe(false);
  });
  it("pinned, both stand side by side", () => expect(daemonsShown({ ...open, pinned: true }, "a", true)).toBe(true));
  it("one run's choice is not another's", () => {
    const d = setDaemons(open, "a", false, false);
    expect(daemonsShown(d, "b", false)).toBe(true);
    expect(daemonsShown(setDaemons(open, "a", true, true), "b", true)).toBe(false);
  });
  it("the one choice of earlier Decks is the usual one", () => {
    expect(daemonsShown(daemonsOf(null, "0"), "a", false)).toBe(false);
    expect(daemonsShown(daemonsOf('{"shown":{"a":true},"pinned":true}', "0"), "a", true)).toBe(true);
  });
});
