import { describe, expect, it } from "vitest";
import { choiceAfter, cursorAfter, cursorOn, digitPick, gridAfter } from "./list";

describe("pick list keys", () => {
  it("wrap: past either end comes the other end", () => {
    expect(cursorAfter("ArrowDown", 2, 3, "wrap")).toBe(0);
    expect(cursorAfter("ArrowUp", 0, 3, "wrap")).toBe(2);
    expect(cursorAfter("ArrowDown", 0, 3, "wrap")).toBe(1);
  });
  it("clamp: stops at either end", () => {
    expect(cursorAfter("ArrowDown", 2, 3, "clamp")).toBe(2);
    expect(cursorAfter("ArrowUp", 0, 3, "clamp")).toBe(0);
    expect(cursorAfter("ArrowUp", 2, 3, "clamp")).toBe(1);
  });
  it("other keys do not move the cursor", () => {
    expect(cursorAfter("Enter", 1, 3, "clamp")).toBeNull();
    expect(cursorAfter("a", 1, 3, "wrap")).toBeNull();
  });
  it("digits pick 1–9 within the list, nothing else", () => {
    expect(digitPick("1", 3)).toBe(0);
    expect(digitPick("3", 3)).toBe(2);
    expect(digitPick("4", 3)).toBeNull();
    expect(digitPick("0", 3)).toBeNull();
    expect(digitPick("x", 3)).toBeNull();
  });
});

describe("radio group keys (ChoiceGroup)", () => {
  const ids = ["dark", "light", "system"];
  const all = () => true;
  it("arrows move to the next / previous choice and wrap; Home and End go to the ends", () => {
    expect(choiceAfter("ArrowRight", "dark", ids, all)).toBe("light");
    expect(choiceAfter("ArrowDown", "system", ids, all)).toBe("dark");
    expect(choiceAfter("ArrowLeft", "dark", ids, all)).toBe("system");
    expect(choiceAfter("ArrowUp", "light", ids, all)).toBe("dark");
    expect(choiceAfter("Home", "system", ids, all)).toBe("dark");
    expect(choiceAfter("End", "dark", ids, all)).toBe("system");
  });
  it("choices that cannot be picked are passed by", () => {
    const onlyDark = (id: string) => id === "dark";
    expect(choiceAfter("ArrowRight", "dark", ids, onlyDark)).toBe("dark");
    expect(choiceAfter("ArrowLeft", "dark", ids, onlyDark)).toBe("dark");
    const noLight = (id: string) => id !== "light";
    expect(choiceAfter("ArrowRight", "dark", ids, noLight)).toBe("system");
    expect(choiceAfter("End", "dark", ["dark", "light"], (id) => id === "dark")).toBe("dark");
  });
  it("from a checked choice that cannot be picked: right to the first available, left to the last", () => {
    const noLight = (id: string) => id !== "light";
    expect(choiceAfter("ArrowRight", "light", ids, noLight)).toBe("dark");
    expect(choiceAfter("ArrowLeft", "light", ids, noLight)).toBe("system");
  });
  it("other keys, or nothing available: null", () => {
    expect(choiceAfter("Enter", "dark", ids, all)).toBeNull();
    expect(choiceAfter(" ", "dark", ids, all)).toBeNull();
    expect(choiceAfter("ArrowRight", "dark", ids, () => false)).toBeNull();
  });
});

describe("gridAfter: a palette five to a row", () => {
  const go = (key: string, at: number) => gridAfter(key, at, 20, 5);
  it("arrows move by one and by a row, and stop at the edges", () => {
    expect([go("ArrowRight", 0), go("ArrowDown", 0), go("ArrowLeft", 6), go("ArrowUp", 6)]).toEqual([1, 5, 5, 1]);
    expect([go("ArrowLeft", 0), go("ArrowUp", 3), go("ArrowRight", 19), go("ArrowDown", 17)]).toEqual([0, 3, 19, 17]);
  });
  it("Home and End; other keys are not its own", () => {
    expect([go("Home", 7), go("End", 7), go("Enter", 7), go("a", 7)]).toEqual([0, 19, null, null]);
  });
});

describe("cursorOn", () => {
  const list = (...ids: string[]) => ids.map((id) => ({ id }));
  it("stays on its option wherever that goes, and is on none when it is gone", () => {
    expect([cursorOn(list("a", "b"), "b"), cursorOn(list("b", "c", "a"), "b"), cursorOn(list("c"), "b")]).toEqual([1, 0, -1]);
  });
  it("is on the first one until it is moved", () => {
    expect([cursorOn(list("a", "b"), null), cursorOn([], null)]).toEqual([0, -1]);
  });
});
