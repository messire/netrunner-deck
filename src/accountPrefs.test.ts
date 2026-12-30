import { beforeEach, describe, expect, it } from "vitest";
import { accountsMode, legacyAutoSwitch, markMigrated, migrationFor, nextAccount, ordered, setLocalAutoSwitch, settingsOf, switchNotice } from "./accountPrefs";
import { LEXICON_IDS } from "./lexicon";
import { wordingFor } from "./lexicon/copy";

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
    expect(switchNotice("box", s, undefined, name)).toBe("box: A@X reached its quota → B@X · 2 runs will resume");
    expect(switchNotice("box", s, 5, name)).toBeNull();
    expect(switchNotice("box", undefined, 0, name)).toBeNull();
    expect(switchNotice("box", { ...s, at_ms: 9, to: null, continued: 0 }, 5, name)).toMatch(/^box: A@X reached its quota and no other identity has room/);
    // The time as this server says it, and as an older one does.
    const until = (wait_until: number | string) => switchNotice("box", { ...s, at_ms: 9, to: null, wait_until }, 5, name);
    expect(until(1_800_000_000_000)).toMatch(/ · until .*\d/);
    expect(until(1_800_000_000_000)).toBe(until("2027-01-15T08:00:00+00:00"));
  });
  it("says why it went back, in every lexicon", () => {
    const s = { at_ms: 5, from: "c@x", to: "a@x", reason: "an account higher in the order has room again", returned: true, continued: 0, wait_until: null };
    expect(switchNotice("box", s, 0, (e) => e)).toBe("box: a@x has room again · switched back from c@x");
    for (const id of LEXICON_IDS) expect(wordingFor(id).alerts.quotaRestored("box", "c@x", "a@x"), id).toMatch(/a@x has room again .* c@x$/);
  });
});

describe("older deck-servers keep Deck's local auto-switch", () => {
  const acc = (number: number, email: string, active: boolean, pct: number) => ({ number, email, active, usage: { fiveHour: { pct } } });
  it("decides who keeps a server's settings", () => {
    const on = { enabled: true, order: [], excluded: [] };
    expect(accountsMode(true, true, on)).toBe("server");
    expect(accountsMode(true, true, null)).toBe("local");
    expect(accountsMode(false, true, null)).toBe("unmanaged");
    expect(accountsMode(true, false, on)).toBe("unmanaged");
  });
  it("takes over only from a server that keeps no settings, not from one that cannot read them", async () => {
    const said = (why: string) => settingsOf(Promise.reject(new Error(`the server refused deck.accounts.autoswitch.get: ${why}`)));
    await expect(said("unknown_method: unknown method deck.accounts.autoswitch.get")).resolves.toBeNull();
    await expect(said("accounts_error: /config/accounts/auto-switch.json: trailing comma")).rejects.toThrow("auto-switch.json");
    const on = { enabled: true, order: [], excluded: [] };
    await expect(settingsOf(Promise.resolve(on))).resolves.toBe(on);
  });
  it("switches at the limit in the user's order, skipping excluded and full accounts", () => {
    const list = [acc(1, "a@x", true, 100), acc(2, "b@x", false, 10), acc(3, "c@x", false, 100), acc(4, "d@x", false, 5)];
    expect(nextAccount(list, { enabled: true, order: [], excluded: [] })).toBe(2);
    expect(nextAccount(list, { enabled: true, order: ["d@x"], excluded: [] })).toBe(4);
    expect(nextAccount(list, { enabled: true, order: [], excluded: ["b@x"] })).toBe(4);
    expect(nextAccount(list, { enabled: false, order: [], excluded: [] })).toBeNull();
    expect(nextAccount([acc(1, "a@x", true, 50), acc(2, "b@x", false, 0)], { enabled: true, order: [], excluded: [] })).toBeNull();
  });
  it("keeps local settings in the old format, so a server that updates gets them once", () => {
    setLocalAutoSwitch({ enabled: false, order: ["b@x"], excluded: ["c@x"] });
    expect(legacyAutoSwitch()).toEqual({ enabled: false, order: ["b@x"], excluded: ["c@x"] });
    expect(migrationFor("srv", { enabled: true, order: [], excluded: [], configured: false })).toEqual({ enabled: false, order: ["b@x"], excluded: ["c@x"] });
  });
});
