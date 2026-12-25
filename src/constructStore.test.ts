import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ServerView } from "./servers";

// Every request to a node waits here until the test answers it.
interface Asked { node: string; method: string; params: any; ok: (v: unknown) => Promise<void>; fail: (e: string) => Promise<void> }
const h = vi.hoisted(() => ({ asked: [] as any[] }));
vi.mock("./api", () => ({
  api: {
    machine: (node: string, method: string, params: unknown) => new Promise((res, rej) => {
      const settled = () => vi.advanceTimersByTimeAsync(0).then(() => {});
      h.asked.push({ node, method: method.replace("deck.construct.", ""), params, ok: (v: unknown) => { res(v); return settled(); }, fail: (e: string) => { rej(new Error(e)); return settled(); } });
    }),
  },
}));
const { createConstructs } = await import("./constructStore");

const server = (id: string, state = "online") => ({ id, name: id.toUpperCase(), kind: "deck-server", status: { state, error: null } }) as unknown as ServerView;
const bots = (...ids: string[]) => ids.map((id) => ({ id, name: id }));
const answer = (seq: number, o: object = {}) => ({ seq, now_ms: Date.now(), bots: bots("bot-1"), ...o });

let dispose = () => {};
/** The store over `a` and `b`; `lists("a")`: the lists asked of a node so far. */
function start(first = [server("a"), server("b")]) {
  const [servers, link] = createSignal(first);
  const store = createRoot((d) => { dispose = d; return createConstructs({ servers, askMove: async () => {}, chatName: () => null }); });
  const asked = (node: string, method: string): Asked[] => h.asked.filter((x: Asked) => x.node === node && x.method === method);
  return { store, link, asked, lists: (id: string) => asked(id, "list"), node: (id: string) => store.nodes().find((n) => n.id === id) };
}
const tick = (ms = 2500) => vi.advanceTimersByTimeAsync(ms);
const unhandled = vi.fn();
beforeEach(() => { vi.useFakeTimers(); h.asked.length = 0; unhandled.mockClear(); process.on("unhandledRejection", unhandled); });
afterEach(async () => {
  dispose();
  vi.useRealTimers();
  await new Promise((r) => setTimeout(r, 0));
  process.off("unhandledRejection", unhandled);
  expect(unhandled).not.toHaveBeenCalled();
});

describe("a node that goes away", () => {
  it("during a command: its result and its error reach the caller, and nothing is asked again", async () => {
    const t = start();
    await t.lists("a")[0].ok(answer(1));
    const good = t.store.act("a", "pause", { id: "bot-1" }), bad = t.store.act("a", "stop", { id: "bot-1" });
    const refused = expect(bad).rejects.toThrow("no such bot");
    t.link([server("b")]);
    await t.asked("a", "pause")[0].ok({ done: 1 });
    await t.asked("a", "stop")[0].fail("no such bot");
    expect(await good).toEqual({ done: 1 });
    await refused;
    expect([t.lists("a").length, t.node("a")]).toEqual([1, undefined]);
  });

  it("linked again it is asked for everything at once, and answers to the old link count for nothing", async () => {
    const t = start();
    await t.lists("a")[0].ok(answer(7));
    await tick();
    expect(t.lists("a")[1].params.since).toBe(7);
    t.link([server("b")]);
    t.link([server("a"), server("b")]);
    expect(t.lists("a")).toHaveLength(3);
    expect(t.lists("a")[2].params.since).toBeNull();
    // The old answer comes first: no data, no relay, and the new request still holds its place.
    await t.lists("a")[1].ok(answer(8, { bots: bots("old"), relays: [{ id: 1, node: "b", method: "list", params: {} }] }));
    expect([t.node("a")?.bots, t.asked("a", "relay.take")]).toEqual([[], []]);
    await tick();
    expect(t.lists("a")).toHaveLength(3);
    await t.lists("a")[2].ok(answer(3, { bots: bots("new") }));
    expect(t.node("a")?.bots.map((b) => b.id)).toEqual(["new"]);
    await tick();
    expect(t.lists("a")[3].params.since).toBe(3);
  });

  for (const [what, error] of [["error", "the link is closed"], ["unknown method", "unknown variant `list`"]])
    it(`a late ${what} of the old link changes nothing after the new answer`, async () => {
      const t = start();
      t.link([server("b")]);
      t.link([server("a"), server("b")]);
      await t.lists("a")[1].ok(answer(3));
      await t.lists("a")[0].fail(error);
      expect(t.node("a")).toMatchObject({ error: null, old: false, bots: bots("bot-1") });
      await tick();
      expect(t.lists("a")[2].params.since).toBe(3);
    });

  it("too old before, it is asked at once when it is linked again", async () => {
    const t = start();
    await t.lists("a")[0].fail("unknown variant `deck.construct.list`");
    expect(t.node("a")?.old).toBe(true);
    await tick();
    expect(t.lists("a")).toHaveLength(1);
    t.link([server("b")]);
    t.link([server("a"), server("b")]);
    expect(t.lists("a")).toHaveLength(2);
  });

  it("leaves its neighbour alone", async () => {
    const t = start();
    await t.lists("b")[0].ok(answer(1));
    t.link([server("b")]);
    await tick();
    await t.lists("b").at(-1)!.ok(answer(2, { bots: bots("x", "y") }));
    expect(t.node("b")?.bots).toHaveLength(2);
    await tick();
    expect(t.lists("b").at(-1)!.params.since).toBe(2);
  });

  it("after the window is gone nothing is asked", async () => {
    const t = start();
    const done = t.store.act("a", "pause", {});
    dispose();
    await t.lists("a")[0].ok(answer(1));
    await t.asked("a", "pause")[0].ok({});
    await done;
    await tick(60_000);
    expect(t.lists("a")).toHaveLength(1);
  });
});

describe("a node that is offline", () => {
  const down = [server("a", "offline"), server("b")];
  it("keeps what it said last and goes on from there", async () => {
    const t = start();
    await t.lists("a")[0].ok(answer(5));
    t.link(down);
    expect(t.node("a")).toMatchObject({ error: "offline", bots: bots("bot-1") });
    await tick();
    expect(t.lists("a")).toHaveLength(1);
    t.link([server("a"), server("b")]);
    expect(t.lists("a")[1].params.since).toBe(5);
    await t.lists("a")[1].ok({ seq: 5, same: true, now_ms: Date.now() });
    expect(t.node("a")).toMatchObject({ error: null, bots: bots("bot-1") });
  });

  it("is marked while a list is on its way, and its late answer does not bring it back", async () => {
    const t = start();
    t.link(down);
    expect(t.node("a")?.error).toBe("offline");
    await t.lists("a")[0].ok(answer(5));
    expect(t.node("a")).toMatchObject({ error: "offline", bots: bots("bot-1") });
    t.link([server("a"), server("b")]);
    await t.lists("a")[1].ok({ seq: 5, same: true, now_ms: Date.now() });
    expect(t.node("a")?.error).toBeNull();
  });

  it("too old before, it is asked at once when it is back", async () => {
    const t = start();
    t.link(down);
    await t.lists("a")[0].fail("unknown variant `deck.construct.list`");
    expect(t.node("a")).toMatchObject({ old: true, error: "offline" });
    t.link([server("a"), server("b")]);
    await t.lists("a")[1].ok(answer(1));
    expect(t.node("a")).toMatchObject({ old: false, error: null });
  });

  it("too old before it went down, it is asked at once when it is back", async () => {
    const t = start();
    await t.lists("a")[0].fail("unknown variant `deck.construct.list`");
    t.link(down);
    t.link([server("a"), server("b")]);
    expect(t.lists("a")).toHaveLength(2);
  });
});

describe("the list", () => {
  it("is read again right after a command, also when one was on its way", async () => {
    const t = start();
    const act = t.store.act("a", "pause", {});
    await t.asked("a", "pause")[0].ok({});
    await act;
    expect(t.lists("a")).toHaveLength(1);
    await t.lists("a")[0].ok(answer(1));
    expect(t.lists("a")).toHaveLength(2);
    await t.lists("a")[1].ok(answer(2));
    expect(t.lists("a")).toHaveLength(2);
    const next = t.store.act("a", "start", {});
    await t.asked("a", "start")[0].ok({});
    await next;
    expect(t.lists("a")).toHaveLength(3);
  });

  it("is asked for in full after an error", async () => {
    const t = start();
    await t.lists("a")[0].ok(answer(5));
    await tick();
    await t.lists("a")[1].fail("the link is closed");
    expect(t.node("a")).toMatchObject({ error: "Error: the link is closed", bots: bots("bot-1") });
    await tick();
    expect(t.lists("a")[2].params.since).toBeNull();
  });

  it("brings a relay, which is taken and answered once", async () => {
    const t = start();
    await t.lists("a")[0].ok(answer(1, { relays: [{ id: 7, node: "b", method: "get", params: { id: "x" } }] }));
    await t.asked("a", "relay.take")[0].ok({ taken: true });
    await t.asked("b", "get")[0].ok({ id: "x" });
    await t.asked("a", "relay.answer")[0].ok({});
    await tick();
    expect(["relay.take", "relay.answer"].map((m) => t.asked("a", m).length)).toEqual([1, 1]);
    expect(t.asked("b", "get")).toHaveLength(1);
  });
});

describe("records a node could not load", () => {
  const broken = [{ id: "bot-9", reason: "bad json" }];
  const same = () => ({ seq: 1, same: true, now_ms: Date.now() });
  it("stay over an unchanged answer and an offline node, and go with a full answer", async () => {
    const t = start();
    await t.lists("a")[0].ok(answer(1, { broken }));
    await t.lists("b")[0].ok(answer(1, { bots: [], broken: [{ id: "bot-9", reason: "no file" }] }));
    await tick();
    await t.lists("a")[1].ok(same());
    expect([t.node("a")?.broken, t.node("b")?.broken[0].reason]).toEqual([broken, "no file"]);
    t.link([server("a", "offline"), server("b")]);
    expect(t.node("a")).toMatchObject({ error: "offline", broken });
    t.link([server("a"), server("b")]);
    await t.lists("a")[2].ok(same());
    expect(t.node("a")).toMatchObject({ error: null, broken });
    await tick();
    await t.lists("a")[3].ok(answer(2, { broken: [] }));
    expect(t.node("a")?.broken).toEqual([]);
  });
  it("an older server says nothing of them, or knows no bots: there are none", async () => {
    const t = start();
    for (const id of ["a", "b"]) await t.lists(id)[0].ok(answer(1, { broken }));
    await tick();
    await t.lists("a")[1].ok(answer(2));
    await t.lists("b")[1].fail("unknown variant `list`");
    expect([t.node("a")?.broken, t.node("b")?.broken]).toEqual([[], []]);
  });
  it("go with their node", async () => {
    const t = start();
    await t.lists("a")[0].ok(answer(1, { broken }));
    t.link([server("b")]);
    t.link([server("a"), server("b")]);
    expect(t.node("a")?.broken).toEqual([]);
  });
});
