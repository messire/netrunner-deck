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
const { createConstructs, Unanswered } = await import("./constructStore");
const { plain } = await import("./constructs");
const { waitingFor } = await import("./decisions");

const server = (id: string, state = "online") => ({ id, name: id.toUpperCase(), kind: "deck-server", status: { state, error: null } }) as unknown as ServerView;
const bots = (...ids: string[]) => ids.map((id) => ({ id, name: id, version: 1, attention: 0, asks: [] }));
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

describe("telling the nodes about each other (#110)", () => {
  const names = (x: Asked) => x.params.nodes.map((n: any) => `${n.name}${n.online ? "" : "?"}`).join();
  const about = { programs: [] };
  it("only the newest telling goes out, whatever order the answers come in", async () => {
    const t = start([server("a")]);
    t.link([server("a"), server("b")]);
    // The second one is through first.
    await t.asked("a", "node")[1].ok(about);
    await t.asked("b", "node")[0].ok(about);
    expect(t.asked("a", "nodes").map(names)).toEqual(["A,B"]);
    await t.asked("a", "node")[0].ok(about);
    expect(t.asked("a", "nodes")).toHaveLength(1);
  });
  it("a newer one waits for the older one on its way to the same node", async () => {
    const t = start([server("a")]);
    await t.asked("a", "node")[0].ok(about);
    expect(t.asked("a", "nodes").map(names)).toEqual(["A"]);
    t.link([server("a"), server("b")]);
    await t.asked("a", "node")[1].ok(about);
    await t.asked("b", "node")[0].ok(about);
    expect([t.asked("a", "nodes").length, t.asked("b", "nodes").length]).toEqual([1, 1]);
    await t.asked("a", "nodes")[0].ok({});
    expect(t.asked("a", "nodes").map(names)).toEqual(["A", "A,B"]);
  });
  it("one that hangs holds the others up for five seconds, and counts as it last was", async () => {
    const t = start();
    await t.asked("a", "node")[0].ok(about);
    expect(t.asked("a", "nodes")).toHaveLength(0);
    await tick(5000);
    expect(t.asked("a", "nodes").map(names)).toEqual(["A,B?"]);
    await t.asked("a", "nodes")[0].ok({});
    await tick(40_000);
    await t.asked("a", "node")[1].ok(about);
    await t.asked("b", "node")[1].ok(about);
    await t.asked("a", "nodes")[1].ok({});
    await t.asked("b", "nodes")[0].ok({});
    await tick(45_000);
    await t.asked("a", "node")[2].ok(about);
    await tick(5000);
    expect(names(t.asked("a", "nodes")[2])).toBe("A,B");
  });
});

describe("the way through Deck's window (src-tauri)", () => {
  // Text of the sources: neither Rust list can be asked from here.
  const texts = import.meta.glob(["./constructs.ts", "./constructStore.ts", "./components/{Bot,Construct}*.tsx", "../src-tauri/src/machine.rs", "../server/crates/deck-constructs/src/relay.rs"], { query: "?raw", import: "default", eager: true }) as Record<string, string>;
  it("lets by every method the panel calls and every one agents may ask of another node", () => {
    const code = Object.entries(texts).filter(([f]) => /\.tsx?$/.test(f)).map(([, t]) => t).join("\n");
    const used = [...code.matchAll(/\b(?:constructCall|call|act|onAct|actOpen)\((?:[\w.!()]+, )?"([a-z_.]+)"/g)].map((m) => m[1]);
    const relay = /const ALLOWED[^=]*= &\[([^\]]*)\]/.exec(texts["../server/crates/deck-constructs/src/relay.rs"])![1];
    const relayed = [...relay.matchAll(/"([a-z_.]+)"/g)].map((m) => m[1]).filter((m) => m !== "move");
    expect(used).toEqual(expect.arrayContaining(["hold.answer", "hold.list", "task.list", "task.set", "ledger.search", "archive.list", "archive.restore", "postmortem", "migration.get", "migration.undo"]));
    const lets = texts["../src-tauri/src/machine.rs"];
    expect([...new Set([...used, ...relayed])].filter((m) => !lets.includes(`"deck.construct.${m}",`))).toEqual([]);
  });
  it("shows the server's sentence without the method and the code", () => {
    expect(plain(new Error("the server refused deck.construct.task.set: not_found: there is no task T-1"))).toBe("there is no task T-1");
  });
});

describe("decisions (#121)", () => {
  const hold = (o: object = {}) => ({ id: "H-1", bot: "bot-1", kind: "call", tool: "Bash", call: { command: "npm publish" }, state: "open", seq: 3, at_ms: 0, due: null, bot_version: 1, ...o });
  const holds = (seq: number, ...list: object[]) => answer(seq, { features: ["holds"], holds: list });
  const asked = async (...list: object[]) => { const t = start(); await t.lists("a")[0].ok(holds(1, ...list)); return t; };
  const why = (p: Promise<unknown>) => p.then(() => null, (e) => (e instanceof Unanswered ? e.why : String(e)));

  it("an answer goes to node, bot, question, seq and version as they were read", async () => {
    const t = await asked(hold());
    const done = t.store.answer(t.store.decisions()[0], { answer: "decline", text: "wait for ann" });
    expect(t.asked("a", "hold.answer")[0].params).toEqual({ id: "bot-1", hold: "H-1", seq: 3, version: 1, answer: "decline", text: "wait for ann" });
    await t.asked("a", "hold.answer")[0].ok({});
    await done;
  });
  it("pressed twice it goes out once, also before the list knows", async () => {
    const t = await asked(hold());
    const d = t.store.decisions()[0];
    const both = [t.store.answer(d, { answer: "allow_once" }), t.store.answer(d, { answer: "allow_once" })];
    await t.asked("a", "hold.answer")[0].ok({});
    await Promise.all(both);
    await t.store.answer(d, { answer: "allow_once" });
    expect(t.asked("a", "hold.answer")).toHaveLength(1);
  });
  it("refused by the wire it can be sent again", async () => {
    const t = await asked(hold());
    const d = t.store.decisions()[0], first = why(t.store.answer(d, { answer: "allow_once" }));
    await t.asked("a", "hold.answer")[0].fail("the link is closed");
    expect(await first).toContain("the link is closed");
    void t.store.answer(d, { answer: "allow_once" }).catch(() => {});
    expect(t.asked("a", "hold.answer")).toHaveLength(2);
  });
  it("one that changed, is gone, or whose node is away is not answered at all", async () => {
    const t = await asked(hold());
    const d = t.store.decisions()[0];
    await tick();
    await t.lists("a")[1].ok(holds(2, hold({ seq: 4, call: { command: "rm -rf /" } })));
    expect(await why(t.store.answer(d, { answer: "allow_once" }))).toBe("changed");
    await tick();
    await t.lists("a")[2].ok(holds(3));
    expect(await why(t.store.answer(d, { answer: "allow_once" }))).toBe("gone");
    t.link([server("a", "offline"), server("b")]);
    expect(await why(t.store.answer(d, { answer: "allow_once" }))).toBe("lost");
    expect(t.asked("a", "hold.answer")).toHaveLength(0);
  });
  for (const [code, what] of [["already_answered", "gone"], ["not_found", "gone"], ["stale", "changed"]])
    it(`the node says ${code}: the user hears that it is ${what}`, async () => {
      const t = await asked(hold());
      const said = why(t.store.answer(t.store.decisions()[0], { answer: "allow_once" }));
      // As Tauri words it (src-tauri/src/herdr.rs).
      await t.asked("a", "hold.answer")[0].fail(`the server refused deck.construct.hold.answer: ${code}: no`);
      expect(await said).toBe(what);
    });
  it("ICE switched off is known at once, also when nothing else changed; a server that says nothing of it is not off", async () => {
    const t = await asked(hold());
    expect(t.node("a")!.ice).toBe(true);
    await tick();
    await t.lists("a")[1].ok({ seq: 1, now_ms: Date.now(), same: true, ice: false });
    expect([t.node("a")!.ice, t.node("a")!.holds.length]).toEqual([false, 1]);
  });
  it("answered elsewhere, its row says how for a minute; the own answer is known as such", async () => {
    const t = await asked(hold(), hold({ id: "H-2" }));
    const own = t.store.answer(t.store.decisions().find((d) => d.hold!.id === "H-2")!, { answer: "allow_once" });
    await t.asked("a", "hold.answer")[0].ok({});
    await own;
    await t.lists("a").at(-1)!.ok(holds(2));
    expect(t.store.settled().map((s) => [s.d.hold!.id, s.mine, s.state])).toEqual([["H-1", false, null], ["H-2", true, null]]);
    expect(t.asked("a", "hold.list").map((x) => x.params)).toEqual([{ id: "bot-1", state: "all" }]);
    await t.asked("a", "hold.list")[0].ok({ holds: [hold({ state: "declined" })] });
    expect(t.store.settled()[0].state).toBe("declined");
    await tick(62_000);
    await t.lists("a").at(-1)!.ok(holds(3));
    expect(t.store.settled()).toEqual([]);
  });
  it("stay over an unchanged answer, wait as unknown while the node is away, and are none on an older server", async () => {
    const t = await asked(hold());
    await tick();
    await t.lists("a")[1].ok({ seq: 1, same: true, now_ms: Date.now() });
    expect([t.store.decisions()[0].state, t.node("a")?.features]).toEqual(["now", ["holds"]]);
    t.link([server("a", "offline"), server("b")]);
    expect([t.store.decisions()[0].state, t.store.settled()]).toEqual(["lost", []]);
    t.link([server("a"), server("b")]);
    // Put back to a build that knows none of it; one from between gave only a number.
    await t.lists("a")[2].ok(answer(1, { holds: 1 }));
    expect([t.store.decisions(), t.node("a")?.features]).toEqual([[], []]);
  });
});

describe("what a server says for Decks that know no holds", () => {
  it("is not shown here, and does not hide what its bot really waits for", async () => {
    const t = start(), queue = { active: 0, max: 1, queued: 0, held: 1, waiting: 2 };
    const [a, b, c] = bots("bot-1", "bot-2", "bot-3").map((x) => ({ ...x, state: "active", waiting: "held: needs a newer Deck" }));
    await t.lists("a")[0].ok(answer(1, { bots: [{ ...a, queue }, b, { ...c, waiting: "the deploy" }] }));
    expect(t.node("a")!.bots.map((x) => x.waiting)).toEqual([null, null, "the deploy"]);
    expect(waitingFor(t.store.nodes()).map((e) => [e.x.bot.id, e.what])).toEqual([["bot-1", "2 on others"], ["bot-3", "the deploy"]]);
  });
});
