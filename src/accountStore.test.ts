import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Account, AccountList } from "./api";
import { ordered, setLocalAutoSwitch, type AutoSwitch, type Switched } from "./accountPrefs";

vi.mock("./tauri", () => ({}));
const { createAccounts } = await import("./accountStore");

beforeEach(() => vi.useFakeTimers());
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

const list = (...emails: string[]): AccountList => ({ managed: true, activeAccountNumber: 1, accounts: emails.map((email, i): Account => ({ number: i + 1, email, active: i === 0 })) });
const ANN = "ann@example.com", BOB = "bob@example.com", EVE = "eve@example.com";
const KEEPS: AutoSwitch = { enabled: true, order: [], excluded: [], configured: true };

/** The accounts of "a" are on screen, "b" is there too; each call waits until the test answers it. */
const start = (o: { ready?: boolean; managed?: boolean; watched?: string[] } = {}) => createRoot((dispose) => {
  const [server, show] = createSignal<string | null>("a"), [ready, setReady] = createSignal(o.ready ?? true), [managed, setManaged] = createSignal(o.managed ?? true);
  const [servers, serversEvent] = createSignal({}, { equals: false });
  let watched = o.watched ?? [];
  const calls: { what: string; ok: (x: unknown) => Promise<void>; no: (why: string) => Promise<void> }[] = [], switched: (string | null)[] = [], told: string[] = [], sent: number[] = [];
  const call = (what: string) => new Promise<never>((ok, no) => {
    const settle = async (work: () => void) => { calls.splice(calls.findIndex((c) => c.ok === mine.ok), 1); work(); await vi.advanceTimersByTimeAsync(0); };
    const mine = { what, ok: (x: unknown) => settle(() => ok(x as never)), no: (why: string) => settle(() => no(new Error(why))) };
    calls.push(mine);
  });
  const accounts = createAccounts({
    server, ready: () => { servers(); return ready(); }, managed: () => { servers(); return managed(); },
    watched: () => (servers(), watched).map((id) => ({ id, name: id.toUpperCase() })),
    api: {
      accountsList: (s) => call(`list ${s}`), accountsSwitch: (s, n) => call(`switch ${s} ${n}`), accountsRemove: (s, n) => call(`remove ${s} ${n}`),
      autoSwitchGet: (s) => call(`get ${s}`), autoSwitchSet: (s) => call(`set ${s}`),
    },
    onSwitched: (s) => switched.push(s), notify: (_, text) => told.push(text), onSettingsSent: () => sent.push(1),
  });
  return {
    accounts, dispose, show, setReady, setManaged, serversEvent: () => serversEvent({}), setWatched: (ids: string[]) => { watched = ids; }, switched, told, sent,
    waits: () => calls.map((c) => c.what),
    /** The oldest call of this name that still waits (`last`: the newest). */
    of: (what: string, last = false) => { const all = calls.filter((c) => c.what === what), c = last ? all.at(-1) : all[0]; if (!c) throw new Error(`no ${what} in ${calls.map((x) => x.what)}`); return c; },
    seen: () => accounts.list()?.accounts.map((a) => a.email.split("@")[0]).join(),
  };
});
const after = (ms: number) => vi.advanceTimersByTimeAsync(ms);

describe("whose answer counts", () => {
  it("a → b → a: what was asked first comes last and changes nothing", async () => {
    const x = start();
    x.show("b"); x.show("a");
    expect(x.waits()).toEqual(["list a", "list b", "list a"]);
    await x.of("list a", true).ok(list(ANN, BOB));
    await x.of("list a").ok(list(EVE));
    await x.of("list b").no("no answer within 20s");
    expect([x.seen(), x.accounts.error()]).toEqual(["ann,bob", null]);
    x.dispose();
  });
  it("nothing of a is shown as b's, nor its error", async () => {
    const x = start();
    await x.of("list a").no("no answer within 20s");
    expect(x.accounts.error()).toMatch("no answer");
    x.show("b");
    expect([x.accounts.list(), x.accounts.error()]).toEqual([undefined, null]);
    x.dispose();
  });
  it.each(["comes", "fails"])("a read from before a SWITCH %s after it: the switch stands", async (how) => {
    const x = start();
    await x.of("list a").ok(list(ANN, BOB));
    x.accounts.refresh();
    void x.accounts.switchTo("a", 2);
    await x.of("switch a 2").ok(list(BOB, ANN));
    expect([x.seen(), x.switched, x.waits()]).toEqual(["bob,ann", ["a"], ["list a", "list a"]]);
    await (how === "comes" ? x.of("list a").ok(list(ANN, BOB)) : x.of("list a").no("no answer within 20s"));
    expect([x.seen(), x.accounts.error()]).toEqual(["bob,ann", null]);
    await x.of("list a").ok(list(BOB, ANN, EVE));
    expect(x.seen()).toBe("bob,ann,eve");
    x.dispose();
  });
  it("nor does it undo a REMOVE, and the next one is not kept waiting", async () => {
    const x = start();
    await x.of("list a").ok(list(ANN, BOB));
    x.accounts.refresh();
    void x.accounts.remove("a", 2);
    await x.of("remove a 2").ok(list(ANN));
    await x.of("list a").no("no answer within 20s");
    expect([x.seen(), x.accounts.error(), x.waits()]).toEqual(["ann", null, []]);
    await after(15_000);
    expect(x.waits()).toEqual(["list a"]);
    x.dispose();
  });
  it("a finished sign-in brings its list, which is then read again", async () => {
    const x = start();
    x.accounts.signedIn("a", list(ANN));
    expect([x.seen(), x.waits()]).toEqual(["ann", ["list a", "list a"]]);
    await x.of("list a").ok(list(EVE));
    expect(x.seen()).toBe("ann");
    x.accounts.signedIn("b", list(BOB));
    expect(x.seen()).toBe("ann");
    x.dispose();
  });
  it("a refused REMOVE is the caller's", async () => {
    const x = start(), refused = expect(x.accounts.remove("a", 1)).rejects.toThrow("it is active");
    await x.of("remove a 1").no("it is active");
    await refused;
    x.dispose();
  });
});

describe("a switch", () => {
  it("one at a time over all servers; elsewhere it shows as another's", async () => {
    const x = start();
    void x.accounts.switchTo("a", 2);
    expect(x.accounts.switching()).toBe(2);
    x.show("b");
    expect(x.accounts.switching()).toBe(0);
    void x.accounts.switchTo("b", 3);
    expect(x.waits()).not.toContain("switch b 3");
    await x.of("list b").ok(list(EVE));
    await x.of("switch a 2").ok(list(BOB, ANN));
    expect([x.accounts.switching(), x.seen(), x.switched]).toEqual([null, "eve", ["a"]]);
    x.dispose();
  });
  it("back on a, its late answer counts", async () => {
    const x = start();
    void x.accounts.switchTo("a", 2);
    x.show("b"); x.show("a");
    await x.of("switch a 2").ok(list(BOB, ANN));
    await x.of("list a").ok(list(ANN, BOB));
    expect(x.seen()).toBe("bob,ann");
    x.dispose();
  });
  it("a refusal is of its own server, until that is read again", async () => {
    const x = start();
    await x.of("list a").ok(list(ANN, BOB));
    void x.accounts.switchTo("a", 2);
    await x.of("switch a 2").no("its login has expired");
    expect([x.accounts.switchError()?.number, x.accounts.switching(), x.seen(), x.switched]).toEqual([2, null, "ann,bob", []]);
    x.show("b");
    expect(x.accounts.switchError()).toBeNull();
    x.show("a");
    await x.of("list a", true).ok(list(ANN, BOB));
    expect(x.accounts.switchError()).toBeNull();
    x.dispose();
  });
});

describe("reading", () => {
  it("a server that fails keeps its last list beside the reason, until it answers", async () => {
    const x = start();
    await x.of("list a").ok(list(ANN));
    await after(15_000);
    await x.of("list a").no("no answer within 20s");
    expect([x.seen(), x.accounts.error()]).toEqual(["ann", "Error: no answer within 20s"]);
    await after(15_000);
    await x.of("list a").ok(list(BOB));
    expect([x.seen(), x.accounts.error()]).toEqual(["bob", null]);
    x.dispose();
  });
  it("a slow server is not asked over again, and its answer counts", async () => {
    const x = start();
    await after(40_000);
    expect(x.waits()).toEqual(["list a"]);
    await x.of("list a").ok(list(ANN));
    expect(x.seen()).toBe("ann");
    x.dispose();
  });
  it("news of the servers that change neither the one shown nor its kind read nothing", async () => {
    const x = start({ ready: false });
    await after(15_000);
    expect(x.waits()).toEqual([]);
    x.setReady(true); x.serversEvent(); x.serversEvent();
    expect(x.waits()).toEqual(["list a"]);
    x.dispose();
  });
  it("a server without accounts is not asked, and nothing can be switched there", async () => {
    const x = start({ managed: false });
    expect(x.accounts.list()?.managed).toBe(false);
    void x.accounts.switchTo("a", 1);
    await after(15_000);
    expect(x.waits()).toEqual([]);
    x.setManaged(true);
    expect(x.waits()).toEqual(["list a"]);
    x.dispose();
  });
});

describe("AUTO-SWITCH", () => {
  const said = (at_ms: number, l: AccountList): AccountList => ({ ...l, switched: { at_ms, from: ANN, to: BOB, reason: "limit", continued: 0, wait_until: null } satisfies Switched });
  const full = (l: AccountList): AccountList => ({ ...l, accounts: l.accounts.map((a) => (a.active ? { ...a, usage: { fiveHour: { pct: 100, resetsAt: null } } } : a)) as Account[] });
  /** "b" is shown and read; the first round over "a" is at its settings. */
  const following = async (first: AccountList) => {
    const x = start({ watched: ["a"] });
    x.show("b");
    await x.of("list a").ok(list(ANN)); // the read of "a" as it was shown
    await x.of("list b").ok(list(EVE));
    await x.of("list a").ok(first);
    return x;
  };

  it("a decision is told once, and only one that came while Deck looked", async () => {
    const x = await following(said(1, list(ANN, BOB)));
    await x.of("get a").ok(KEEPS);
    expect(x.told).toEqual([]);
    for (let i = 0; i < 2; i++) {
      await after(30_000);
      await x.of("list a").ok(said(2, list(BOB, ANN)));
      await x.of("get a").ok(KEEPS);
    }
    expect([x.told.length, x.switched, x.seen()]).toEqual([1, ["a"], "eve"]);
    x.dispose();
  });
  it("its list is shown, but never over a switch that was answered meanwhile", async () => {
    for (const meanwhile of [false, true]) {
      const x = await following(said(1, list(ANN, BOB)));
      await x.of("get a").ok(KEEPS);
      x.show("a");
      await x.of("list a").ok(list(ANN, BOB));
      await after(15_000);
      await x.of("list a").ok(list(ANN, BOB));
      await after(15_000);
      await x.of("list a").ok(list(ANN, BOB)); // the poll; the round asked after it
      if (meanwhile) { void x.accounts.switchTo("a", 2); await x.of("switch a 2").ok(list(EVE, ANN)); }
      await x.of("list a").ok(said(2, list(BOB, ANN)));
      expect([x.told.length, x.seen()]).toEqual([1, meanwhile ? "eve,ann" : "bob,ann"]);
      if (meanwhile) { await x.of("list a").ok(list(EVE, ANN, BOB)); expect(x.seen()).toBe("eve,ann,bob"); }
      x.dispose();
    }
  });
  it("a read that was asked before its list, and answers after it, does not bring the old one back", async () => {
    const x = await following(said(1, list(ANN, BOB)));
    await x.of("get a").ok(KEEPS);
    x.show("a");
    await x.of("list a").ok(list(ANN, BOB));
    await after(30_000);
    const poll = x.of("list a"), round = x.of("list a", true);
    await round.ok(said(2, list(BOB, ANN)));
    await poll.ok(list(ANN, BOB));
    expect(x.seen()).toBe("bob,ann");
    x.dispose();
  });
  it("its list takes the reason of a failed read away, which the read that still runs no longer does", async () => {
    const x = await following(said(1, list(ANN, BOB)));
    await x.of("get a").ok(KEEPS);
    x.show("a");
    await x.of("list a").no("no answer");
    expect(x.accounts.error()).toContain("no answer");
    await after(30_000);
    const poll = x.of("list a"), round = x.of("list a", true);
    await round.ok(said(2, list(BOB, ANN)));
    await poll.ok(list(ANN, BOB));
    expect([x.seen(), x.accounts.error()]).toEqual(["bob,ann", null]);
    x.dispose();
  });
  it("Deck switches a server too old to do it, at most once in two minutes", async () => {
    setLocalAutoSwitch({ enabled: true, order: [], excluded: [] });
    const x = await following(full(list(ANN, BOB)));
    await x.of("get a").no("unknown method deck.accounts.autoswitch.get");
    await x.of("switch a 2").ok(list(BOB, ANN));
    expect([x.told.length, x.switched]).toEqual([1, ["a"]]);
    await after(30_000);
    await x.of("list a").ok(full(list(BOB, ANN)));
    await x.of("get a").no("unknown method deck.accounts.autoswitch.get");
    expect(x.waits()).not.toContain("switch a 2");
    x.dispose();
  });
  it("a server that cannot read its settings is left alone (#195)", async () => {
    const x = await following(full(list(ANN, BOB)));
    await x.of("get a").no("the settings cannot be read");
    expect(x.waits()).toEqual([]);
    x.dispose();
  });
  it("one that fails or is out of reach keeps no other from its turn", async () => {
    const x = start({ watched: ["b", "c", "d"] });
    x.setWatched(["b", "d"]);
    await x.of("list b").no("no answer within 20s");
    expect(x.waits()).toEqual(["list a", "list d"]);
    x.dispose();
  });
  it("a server without settings gets Deck's older ones once", async () => {
    const kept = new Map([["deck.accountAutoSwitch", '{"on":true}']]);
    vi.stubGlobal("localStorage", { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => kept.set(k, v) });
    const x = await following(list(ANN));
    await x.of("get a").ok({ ...KEEPS, configured: false });
    await x.of("set a").ok(KEEPS);
    expect(x.sent).toHaveLength(1);
    await after(30_000);
    await x.of("list a").ok(list(ANN));
    await x.of("get a").ok({ ...KEEPS, configured: false });
    expect(x.waits()).not.toContain("set a");
    x.dispose();
  });
});

describe("the order of IDENTITIES (#254)", () => {
  const keeps = (...order: string[]): AutoSwitch => ({ ...KEEPS, order });
  const shown = (x: ReturnType<typeof start>) => ordered(x.accounts.list()?.accounts ?? [], x.accounts.order()).map((a) => `${a.email.split("@")[0]}${a.number}${a.active ? "*" : ""}`).join();
  beforeEach(() => { const kept = new Map<string, string>(); vi.stubGlobal("localStorage", { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => kept.set(k, v) }); });
  const open = async (order: string[], emails = [ANN, BOB, EVE]) => {
    const x = start({ watched: ["a", "b"] });
    await x.of("list a").ok(list(...emails));
    await x.of("get a").ok(keeps(...order));
    return x;
  };
  it("is asked for at the start, once, and each card keeps its own number in the server's list", async () => {
    const x = await open([ANN, EVE, BOB]);
    expect([shown(x), x.waits().filter((w) => w === "get a")]).toEqual(["ann1*,eve3,bob2", []]);
    void x.accounts.switchTo("a", ordered(x.accounts.list()!.accounts, x.accounts.order())[1].number);
    expect(x.waits()).toContain("switch a 3");
    x.dispose();
  });
  it("new identities come last, removed ones leave no gap, and one switched off in AUTO-SWITCH keeps its place", async () => {
    const x = start({ watched: ["a"] });
    await x.of("list a").ok(list("new@example.com", BOB, ANN));
    await x.of("get a").ok({ enabled: false, order: [ANN, "gone@example.com", BOB], excluded: [BOB], configured: true });
    expect(shown(x)).toBe("ann3,bob2,new1*");
    x.dispose();
  });
  it("a change stands at once; a refusal brings back what the server confirmed", async () => {
    const x = await open([ANN, EVE, BOB]);
    const save = x.accounts.saveSettings("a", keeps(EVE, ANN, BOB)).catch((e) => String(e));
    expect(shown(x)).toBe("eve3,ann1*,bob2");
    await x.of("set a").no("disk full");
    expect([await save, shown(x)]).toEqual(["Error: disk full", "ann1*,eve3,bob2"]);
    x.dispose();
  });
  it("of two quick changes the last one counts, whatever is answered first, and an older read changes nothing", async () => {
    const x = await open([ANN, BOB, EVE]);
    void x.accounts.readSettings("a");
    void x.accounts.saveSettings("a", keeps(BOB, ANN, EVE));
    void x.accounts.saveSettings("a", keeps(BOB, EVE, ANN));
    await x.of("set a", true).ok(keeps(BOB, EVE, ANN));
    await x.of("set a").ok(keeps(BOB, ANN, EVE));
    await x.of("get a").ok(keeps(ANN, BOB, EVE));
    expect(shown(x)).toBe("bob2,eve3,ann1*");
    x.dispose();
  });
  it("each node has its own, and one's late answer does not touch the other", async () => {
    const x = start({ watched: ["a", "b"] });
    await x.of("list a").ok(list(ANN, BOB));
    x.show("b");
    await x.of("list b", true).ok(list(ANN, BOB));
    await x.of("get b").ok(keeps(BOB, ANN));
    await x.of("get a").ok(keeps(ANN, BOB));
    expect(shown(x)).toBe("bob2,ann1*");
    x.show("a");
    await x.of("list a", true).ok(list(ANN, BOB));
    expect(shown(x)).toBe("ann1*,bob2");
    x.dispose();
  });
  it("is read again when the node is back; while it cannot be read the last one stays, over a restart too", async () => {
    const x = await open([EVE, ANN, BOB]);
    x.setWatched([]); x.serversEvent();
    x.setWatched(["a"]); x.serversEvent();
    await x.of("get a").no("the settings cannot be read");
    expect(shown(x)).toBe("eve3,ann1*,bob2");
    x.dispose();
    const again = start({ watched: ["a"] });
    await again.of("list a").ok(list(ANN, BOB, EVE));
    await again.of("get a").no("the settings cannot be read");
    expect(shown(again)).toBe("eve3,ann1*,bob2");
    again.dispose();
  });
  it("a node too old to keep settings stands in Deck's own order", async () => {
    setLocalAutoSwitch({ enabled: false, order: [BOB, ANN], excluded: [] });
    const x = start({ watched: ["a"] });
    await x.of("list a").ok(list(ANN, BOB));
    expect(shown(x)).toBe("ann1*,bob2");
    await x.of("get a").no("unknown method deck.accounts.autoswitch.get");
    expect(shown(x)).toBe("bob2,ann1*");
    setLocalAutoSwitch({ enabled: true, order: [ANN, BOB], excluded: [] });
    expect(shown(x)).toBe("ann1*,bob2");
    x.dispose();
  });
});

describe("after dispose", () => {
  it("nothing is asked any more, and late answers change and call nothing", async () => {
    const x = start({ watched: ["b"] });
    await x.of("list a").ok(list(ANN, BOB));
    x.accounts.refresh();
    void x.accounts.switchTo("a", 2);
    x.dispose();
    expect(vi.getTimerCount()).toBe(0);
    await x.of("switch a 2").ok(list(BOB, ANN));
    await x.of("list a").no("no answer within 20s");
    await x.of("list b").ok(list(EVE));
    x.show("b");
    await after(60_000);
    expect([x.waits(), x.seen(), x.accounts.error(), x.switched, x.told]).toEqual([[], "ann,bob", null, [], []]);
  });
  it.each(["list", "get", "set"])("a round that waits for %s ends there: no switch, no settings", async (at) => {
    const kept = new Map([["deck.accountAutoSwitch", '{"on":true}']]);
    vi.stubGlobal("localStorage", { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => kept.set(k, v) });
    const x = start({ watched: ["b", "c"] });
    const answers = { list: list(ANN), get: { ...KEEPS, configured: false }, set: KEEPS };
    for (const step of ["list", "get", "set"] as const) {
      if (step === at) { x.dispose(); await x.of(`${step} b`).ok(answers[step]); break; }
      await x.of(`${step} b`).ok(answers[step]);
    }
    expect([x.waits(), x.sent]).toEqual([["list a"], []]);
  });
});
