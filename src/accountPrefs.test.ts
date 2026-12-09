import { beforeEach, describe, expect, it } from "vitest";
import { legacyAutoSwitch, markMigrated, migrationFor, ordered, switchNotice } from "./accountPrefs";

const store = new Map<string, string>();
beforeEach(() => {
  store.clear();
  (globalThis as any).localStorage = { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v) };
});

describe("auto-switch on the server", () => {
  it("sorts unknown accounts after the ordered ones", () => {
    expect(ordered([{ email: "a@x" }, { email: "b@x" }, { email: "c@x" }], ["c@x"]).map((a) => a.email)).toEqual(["c@x", "a@x", "b@x"]);
  });
  it("sends Deck's older local settings once, only to a server that has none", () => {
    store.set("deck.accountAutoSwitch", JSON.stringify({ on: false, order: ["b@x"], off: ["c@x"] }));
    expect(legacyAutoSwitch()).toEqual({ enabled: false, order: ["b@x"], excluded: ["c@x"] });
    const fresh = { enabled: true, order: [], excluded: [], configured: false };
    expect(migrationFor("s1", { ...fresh, configured: true })).toBeNull();
    expect(migrationFor("s1", fresh)).toEqual({ enabled: false, order: ["b@x"], excluded: ["c@x"] });
    markMigrated("s1");
    expect(migrationFor("s1", fresh)).toBeNull();
    expect(migrationFor("s2", fresh)).not.toBeNull();
  });
  it("has nothing to send without local settings", () => {
    expect(migrationFor("s1", { enabled: true, order: [], excluded: [], configured: false })).toBeNull();
  });
  it("tells a new switch once", () => {
    const name = (e: string) => e.toUpperCase();
    const s = { at_ms: 5, from: "a@x", to: "b@x", reason: "usage at the limit", continued: 2, wait_until: null };
    expect(switchNotice("box", s, undefined, name)).toBe("box: A@X reached its limit → B@X · 2 sessions will continue");
    expect(switchNotice("box", s, 5, name)).toBeNull();
    expect(switchNotice("box", undefined, 0, name)).toBeNull();
    expect(switchNotice("box", { ...s, at_ms: 9, to: null, continued: 0 }, 5, name)).toMatch(/^box: A@X reached its limit and no other account has room/);
  });
});
