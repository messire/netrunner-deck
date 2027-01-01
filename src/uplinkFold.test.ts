import { describe, expect, it } from "vitest";
import { entryKey, readFolded, toggled, withAll, writeFolded, type Folded } from "./uplinkFold";

const a1 = entryKey("node-a", "u1"), a2 = entryKey("node-a", "u2"), b1 = entryKey("node-b", "u1");
const none: Folded = new Set();

describe("folded entries of UPLINK", () => {
  it("one entry folds and opens, the others stay", () => {
    const one = toggled(none, a1);
    expect([one.has(a1), one.has(a2)]).toEqual([true, false]);
    expect([...toggled(one, a1)]).toEqual([]);
    expect(none.size).toBe(0);
  });

  it("the same id on another node is another entry", () => {
    expect(toggled(none, a1).has(b1)).toBe(false);
    expect(entryKey("a|b", "c")).not.toBe(entryKey("a", "b|c"));
  });

  it("all of those shown, and none of those a filter hides", () => {
    const hidden = toggled(none, b1);
    const all = withAll(hidden, [a1, a2], true);
    expect([...all].sort()).toEqual([a1, a2, b1].sort());
    expect([...withAll(all, [a1, a2], false)]).toEqual([b1]);
  });

  it("is kept over a restart, and a broken store is an empty one", () => {
    expect([...readFolded(writeFolded(withAll(none, [a1, b1], true)))]).toEqual([a1, b1]);
    for (const raw of [null, "", "{", "7", "{\"a\":1}"]) expect(readFolded(raw).size).toBe(0);
    expect([...readFolded("[1,\"x\",null]")]).toEqual(["x"]);
  });

  it("keeps the latest when there are too many", () => {
    const many = withAll(none, Array.from({ length: 600 }, (_, i) => `k${i}`), true);
    const kept = readFolded(writeFolded(many));
    expect([kept.size, kept.has("k0"), kept.has("k599")]).toEqual([500, false, true]);
  });
});
