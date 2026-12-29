import { describe, expect, it } from "vitest";
import { ASK_MS, REPLACED_MS, SILENT_MS, createConfirming, judged, restsOf, type Fate } from "./confirm";
import { emptyAgent, applyMsg } from "./agent";
import { createPendings, sending, settle, taken, type Holder, type Pending } from "./pending";
import { ChatBuilder, parseLine } from "./transcript";

const LOOK = 5000;
const fate = (state: Fate["state"], written = false): Fate => ({ state, written });
const given = (id: string, o: Partial<Pending> = {}): Pending => ({ id, text: id, images: [], files: [], at: 1000, state: "queued", uuid: `uuid-${id}`, given: { server: "s1", host: "h1" }, ...o });

/** A chat at rest over a node that says `says` of every message ("cut": the link breaks). */
function chat(list: Pending[], says: Fate | null | "cut" = fate("given")) {
  const book = createPendings();
  book.change("p", () => list);
  const node = { says, asked: [] as string[], holds: [] as (() => void)[], slow: false };
  const now: { of: Holder } = { of: { server: "s1", host: "h1" } };
  const c = createConfirming({
    list: book.of, change: book.change, holder: () => now.of, names: book.named,
    ask: async (_, uuid) => {
      node.asked.push(uuid);
      const says = node.says;
      if (node.slow) await new Promise<void>((ok) => node.holds.push(ok));
      if (says === "cut") throw new Error("the link broke");
      return says;
    },
  });
  c.rests("p");
  const wait = async (ms: number) => { for (let t = 0; t < ms; t += LOOK) { const l = c.look(LOOK); if (!node.slow) await l; } };
  return { book, node, now, c, wait, list: () => book.of("p"), states: () => book.of("p").map((m) => m.state) };
}

describe("a message nobody says anything of", () => {
  it("is asked about before anything is said of it", async () => {
    const c = chat([given("a")]);
    await c.wait(ASK_MS - LOOK);
    expect(c.node.asked).toEqual([]);
    await c.wait(LOOK);
    expect([c.node.asked, c.states()]).toEqual([["uuid-a"], ["queued"]]);
  });
  it("that the conversation has is delivered, though its line is on no page that was read", async () => {
    // Much was written after it: the page that was read has only the end.
    const page = new ChatBuilder();
    page.push(parseLine(JSON.stringify({ type: "assistant", uuid: "a9", message: { id: "m9", content: [{ type: "text", text: "the end" }] } })));
    for (const host of ["h1", "h2"]) {
      const c = chat([given("a")], fate("unknown", true));
      c.now.of = { server: "s1", host };
      c.book.change("p", (l) => settle(l, page.state().items, (u) => page.has(u)));
      await c.wait(SILENT_MS * 2);
      expect(c.list()).toEqual([]);
    }
  });
  it("that Claude is at is not doubted, however long it takes", async () => {
    const c = chat([given("a")], fate("begun"));
    c.now.of = { server: "s2", host: "h2" };
    await c.wait(SILENT_MS * 10);
    expect(c.states()).toEqual(["queued"]);
    c.node.says = fate("taken");
    await c.wait(SILENT_MS * 10);
    expect(c.states()).toEqual(["taken"]);
  });
  it("is not confirmed only when the node does not know either, sooner when its host or server was replaced", async () => {
    for (const [of, ms] of [[{ server: "s2", host: "h2" }, REPLACED_MS], [{ server: "s2" }, REPLACED_MS], [{ server: "s1", host: "h1" }, SILENT_MS], [{}, SILENT_MS]] as const) {
      const c = chat([given("a")], fate("unknown"));
      c.now.of = of;
      await c.wait(ms - LOOK);
      expect(c.states()).toEqual(["queued"]);
      await c.wait(LOOK);
      expect(c.list()).toEqual([{ ...given("a"), state: "unsure", silent: true, hint: true }]);
    }
  });
  it("of an older server is not confirmed after the same time, with the hint to look above", async () => {
    const c = chat([given("a")], null);
    await c.wait(SILENT_MS - LOOK);
    expect(c.states()).toEqual(["queued"]);
    await c.wait(LOOK);
    expect(c.list()[0]).toMatchObject({ state: "unsure", silent: true, hint: true });
  });
  it("is waited for anew when the host changes", async () => {
    const c = chat([given("a")], fate("unknown"));
    await c.wait(REPLACED_MS);
    c.now.of = { server: "s1", host: "h2" };
    await c.wait(REPLACED_MS - LOOK);
    expect(c.states()).toEqual(["queued"]);
    await c.wait(LOOK);
    expect(c.states()).toEqual(["unsure"]);
  });
  it("is waited for anew when the agent worked, also when it began while the node was asked", async () => {
    const c = chat([given("a")], fate("unknown"));
    c.now.of = { server: "s2" };
    await c.wait(REPLACED_MS - LOOK);
    c.c.rests("p");
    await c.wait(REPLACED_MS - LOOK);
    expect(c.states()).toEqual(["queued"]);
    c.node.slow = true;
    await c.wait(LOOK);
    c.c.rests("");
    c.node.holds.forEach((ok) => ok());
    for (let i = 0; i < 10; i++) await Promise.resolve();
    expect(c.states()).toEqual(["queued"]);
  });
  it("is not judged by a question that got no answer", async () => {
    const c = chat([given("a")], "cut");
    await c.wait(SILENT_MS * 2);
    expect(c.states()).toEqual(["queued"]);
    c.node.says = fate("unknown");
    await c.wait(LOOK);
    expect(c.states()).toEqual(["unsure"]);
  });
  it("is asked about less and less, and one question at a time", async () => {
    const c = chat([given("a", { state: "taken" })], fate("taken"));
    await c.wait(SILENT_MS * 8);
    expect(c.node.asked.length).toBeLessThan(10);
    c.c.rests("p");
    c.node.slow = true; c.node.asked.length = 0;
    await c.wait(SILENT_MS);
    expect(c.node.asked).toHaveLength(1);
  });
  it("is asked about only when it was handed over; a received one goes when it is written down", async () => {
    const c = chat([given("a", { state: "sending" }), given("b", { state: "failed" }), given("c", { state: "unsure" }), given("d", { state: "taken" })], fate("unknown", true));
    await c.wait(SILENT_MS);
    expect([c.node.asked, c.states()]).toEqual([["uuid-d"], ["sending", "failed", "unsure"]]);
  });
});

describe("what the node says of a message", () => {
  const a = given("a");
  it("dropped: it was not delivered", () => expect(judged([a], a, fate("dropped"), false)).toEqual([{ ...a, state: "failed" }]));
  it("passed over, by a hook: sent again it is a new message", () => {
    const [m] = judged([a], a, fate("passed"), false);
    expect(m).toEqual({ ...a, state: "unsure", silent: true, spent: true });
    const again = sending(m, () => "new");
    expect([again.uuid, again.spent, again.state]).toEqual(["new", undefined, "sending"]);
    // One that is only not confirmed keeps it: who still knows it does not take it twice.
    expect(sending(judged([a], a, fate("unknown"), true)[0], () => "new").uuid).toBe("uuid-a");
  });
  it("passed over although it was said again: a hook blocked it with those it waited with", () => {
    expect(judged([{ ...a, state: "taken" }], a, fate("passed"), false)).toEqual([{ ...a, state: "unsure", silent: true, spent: true }]);
  });
  it("nothing, or that it does not know it: only then the chat has to show whether it arrived", () => {
    expect([null, fate("unknown"), fate("given"), fate("passed")].map((f) => judged([a], a, f, true)[0].hint)).toEqual([true, true, undefined, undefined]);
  });
  it("is of the message that was asked about, not of what became of it since", () => {
    for (const l of [[{ ...a, uuid: "new" }], [{ ...a, state: "sending" as const }], []]) expect(judged(l, a, fate("dropped", true), true)).toBe(l);
  });
  it("tells that the host knows messages by uuid, unless it cannot say", async () => {
    const c = chat([a], null);
    await c.wait(ASK_MS);
    expect(c.book.names("p")).toBe("");
    c.c.rests("p"); c.node.says = fate("begun");
    await c.wait(ASK_MS);
    expect(c.book.names("p")).toBe("h1");
  });
  it("one heard of late is delivered after all", () => {
    const l = judged([a], a, null, true);
    expect(taken(l, { uuid: "uuid-a", text: "a" })[0]).toMatchObject({ state: "taken", silent: undefined, hint: undefined });
  });
});

describe("a chat at rest", () => {
  const idle = { ...emptyAgent("h1"), connected: true };
  const of = (o: Partial<Parameters<typeof restsOf>[0]>) => restsOf({ agent: idle, answers: true, loaded: true, failed: false, ...o });
  it("is one that does nothing, asks nothing, and whose transcript was read", () => {
    expect(of({})).toBe(true);
    expect([of({ agent: { ...idle, busy: true } }), of({ agent: null }), of({ answers: false }), of({ loaded: false }), of({ failed: true })]).toEqual([false, false, false, false, false]);
    expect(of({ agent: { ...idle, busy: true, connected: false } })).toBe(true);
  });
  it("is not one where Claude is at a message that it says again only at the end", () => {
    const life = (state: string) => ({ type: "command_lifecycle", command_uuid: "u1", state });
    const at = applyMsg(idle, life("started"));
    expect([at.busy, of({ agent: at })]).toEqual([false, false]);
    for (const end of ["completed", "cancelled"]) expect(of({ agent: applyMsg(at, life(end)) })).toBe(true);
    for (const end of [{ type: "result", subtype: "success" }, { type: "deck_host", state: "exited" }, { type: "deck_host", state: "running" }]) expect(applyMsg(at, end).onto).toBe("");
  });
});
