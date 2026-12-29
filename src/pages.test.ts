import { describe, expect, it } from "vitest";
import { ChatBuilder, parseLine } from "./transcript";
import { blankOf, createReads, isCancelled, joinOf, newestOf, readsOn, type ReadEnd } from "./pages";

const chunk = (start: number, end: number, o: { reset?: boolean; more?: boolean; stale?: boolean } = {}) => ({ start, end, ...o });

const settle = async () => { for (let i = 0; i < 10; i++) await Promise.resolve(); };

/** A chat over a node played by the test: each read says what the node had when it answered, whenever the test lets it. */
function chat(up = true) {
  const node = { a: ["m1"], b: ["x1"] } as Record<string, string[]>;
  const shown: Record<string, string[]> = {};
  const out: { id: string; ok: () => Promise<void>; fail: () => Promise<void>; left: () => Promise<void> }[] = [];
  const timers: { work: () => void; ms: number }[] = [];
  const view = { on: "a" };
  const reads = createReads({
    on: () => view.on,
    read: (id) => new Promise<ReadEnd>((done, broke) => {
      const has = [...node[id]];
      out.push({ id, ok: () => { shown[id] = has; done("ok"); return settle(); }, fail: () => { broke(new Error("no link")); return settle(); }, left: () => { done("left"); return settle(); } });
    }),
    later: (work, ms) => timers.push({ work, ms }),
  }, up);
  /** The record of the chat on screen names this answer. */
  const record = (id: string) => { const of = view.on; reads.names(() => (shown[of] ?? []).includes(id)); };
  return { reads, node, shown, out, timers, view, record };
}

describe("the last answer that the node's record names", () => {
  it("is read when the record is there before the chat's own stream", async () => {
    const c = chat();
    void c.reads.pull(); await c.out[0].ok();
    c.node.a.push("m2");
    c.record("m2");
    expect(c.out).toHaveLength(2);
    await c.out[1].ok();
    expect([c.shown.a, c.reads.done()]).toEqual([["m1", "m2"], true]);
  });
  it("is read when the record comes while an older page is on its way", async () => {
    const c = chat();
    void c.reads.pull();
    c.node.a.push("m2");
    c.record("m2");
    await c.out[0].ok();
    expect([c.shown.a, c.out.length]).toEqual([["m1"], 2]);
    await c.out[1].ok();
    expect(c.shown.a).toEqual(["m1", "m2"]);
  });
  it("is not read again when that page has it, nor when the chat does", async () => {
    const c = chat();
    void c.reads.pull(); c.record("m1");
    await c.out[0].ok();
    c.record("m1");
    expect(c.out).toHaveLength(1);
  });
  it("is asked for once when the transcript does not have it yet: its growth is told", async () => {
    const c = chat();
    void c.reads.pull(); await c.out[0].ok();
    c.record("m2"); await c.out[1].ok();
    expect([c.out.length, c.timers.length]).toEqual([2, 0]);
    c.node.a.push("m2"); void c.reads.pull(); await c.out[2].ok();
    expect(c.shown.a).toContain("m2");
  });
  it("is read after a cut in which its read broke, although the node was never seen to go", async () => {
    const c = chat();
    void c.reads.pull(); await c.out[0].ok();
    c.node.a.push("m2"); c.record("m2");
    await c.out[1].fail();
    expect([c.reads.done(), c.timers.map((t) => t.ms)]).toEqual([false, [1000]]);
    c.timers[0].work(); await c.out[2].fail();
    expect(c.timers.map((t) => t.ms)).toEqual([1000, 2000]);
    c.timers[1].work(); await c.out[3].ok();
    expect([c.shown.a, c.reads.done(), c.timers.length]).toEqual([["m1", "m2"], true, 2]);
  });
  it("of the chat that left the screen is not looked for in the next one", async () => {
    const c = chat();
    void c.reads.pull(); c.record("m2");
    c.view.on = "b"; void c.reads.pull();
    await c.out[0].left();
    expect(c.out.map((r) => r.id)).toEqual(["a", "b"]);
    await c.out[1].ok();
    expect(c.out).toHaveLength(2);
  });
});

describe("which answer is looked for", () => {
  const record = (id?: string, session = "s") => ({ session, last_reply: id ? { id } : null });
  it("the one that the record of this very conversation names, once its transcript was read", () => {
    expect(newestOf(record("m2"), "s", true)).toBe("m2");
    expect([newestOf(record("m2"), "s", false), newestOf(record("m2", "before"), "s", true), newestOf(record(), "s", true), newestOf(undefined, "s", true), newestOf(record("m2", ""), "", true)]).toEqual(["", "", "", "", ""]);
  });
  it("is found in the transcript that the read brought", async () => {
    const node = [["m1", "one"]], b = new ChatBuilder();
    let from = 0;
    const reads = createReads({ on: () => "s", read: async () => {
      b.push(node.slice(from).flatMap(([id, text]) => parseLine(JSON.stringify({ type: "assistant", uuid: `u${id}`, message: { id, content: [{ type: "text", text }] } }))));
      from = node.length;
      return "ok" as ReadEnd;
    } });
    await reads.pull();
    node.push(["m2", "two"]);
    reads.names(() => b.hasReply(newestOf(record("m2"), "s", true)));
    await settle();
    expect(b.state().items.map((i) => (i.kind === "assistant" ? i.text : ""))).toEqual(["one", "two"]);
  });
});

describe("what could not be read", () => {
  it("is read once the server answers, and only then", async () => {
    const c = chat(false);
    void c.reads.pull(); await c.out[0].fail();
    c.reads.link(false);
    expect([c.out.length, c.timers.length]).toEqual([1, 0]);
    c.reads.link(true);
    expect([c.out.length, c.reads.up()]).toEqual([2, true]);
    await c.out[1].ok();
    c.reads.link(true); c.reads.link(false); c.reads.link(true);
    expect(c.out).toHaveLength(2);
  });
  it("a read that was out when the server came back and fails is made again at once", async () => {
    const c = chat(false);
    void c.reads.pull(); c.reads.link(true);
    expect(c.out).toHaveLength(1);
    await c.out[0].fail();
    expect([c.out.length, c.timers.length]).toEqual([2, 0]);
  });
  it("is not read for another chat, whose server does answer", async () => {
    const c = chat(false);
    void c.reads.pull(); await c.out[0].fail();
    c.view.on = "b"; c.reads.link(true);
    expect(c.out).toHaveLength(1);
    c.view.on = "a"; c.reads.link(false); c.reads.link(true);
    expect(c.out).toHaveLength(2);
  });
  it("is not tried again after another read, for another chat, or once the chat is closed", async () => {
    const c = chat();
    void c.reads.pull(); await c.out[0].fail();
    void c.reads.pull(); await c.out[1].ok();
    c.timers[0].work();
    expect(c.out).toHaveLength(2);
    void c.reads.pull(); await c.out[2].fail();
    c.view.on = "b"; c.timers[1].work();
    expect(c.out).toHaveLength(3);
    c.view.on = "a"; c.reads.stop(); c.timers[1].work();
    expect(c.out).toHaveLength(3);
  });
  it("what grew while a read ran is read after it, once", async () => {
    const c = chat();
    void c.reads.pull(); void c.reads.pull(); void c.reads.pull();
    await c.out[0].ok(); await c.out[1].ok();
    expect(c.out).toHaveLength(2);
  });
});

describe("a chat without messages", () => {
  const of = (o: Partial<Parameters<typeof blankOf>[0]>) => blankOf({ session: "s", read: false, known: true, held: null, ...o });
  it("is new only when that is known", () => {
    expect([of({ read: true }), of({ read: true, held: "offline" }), of({ session: "" })]).toEqual(["new", "new", "new"]);
    expect([of({ held: "offline" }), of({ session: "", held: "offline" }), of({ held: "stale" }), of({ session: "", held: "stale" })]).toEqual(["offline", "offline", "linking", "linking"]);
    expect([of({}), of({ held: "away" }), of({ session: "", known: false })]).toEqual(["loading", "loading", null]);
  });
});

describe("a read of the transcript", () => {
  it("follows, stands alone or brings nothing", () => {
    expect(joinOf({ start: 0, end: 0 }, chunk(400, 900))).toBe("replace");
    expect(joinOf({ start: 400, end: 900 }, chunk(900, 950))).toBe("append");
    expect(joinOf({ start: 400, end: 900 }, chunk(900, 900))).toBe("none");
  });
  it("a gap is not joined: the newest lines stand alone", () => {
    expect(joinOf({ start: 400, end: 900 }, chunk(901, 2000))).toBe("replace");
  });
  it("another file under the same id replaces, shorter or not", () => {
    expect(joinOf({ start: 0, end: 900 }, chunk(0, 100, { reset: true }))).toBe("replace");
    expect(joinOf({ start: 0, end: 900 }, chunk(0, 900, { reset: true }))).toBe("replace");
  });
  it("reads on while there is more, and never in place", () => {
    const shown = { start: 0, end: 900 };
    expect(readsOn(shown, chunk(900, 1000, { more: true }))).toBe(true);
    expect(readsOn(shown, chunk(900, 1000))).toBe(false);
    expect(readsOn(shown, chunk(900, 900, { more: true }))).toBe(false);
    expect(readsOn({ start: 0, end: 0 }, chunk(0, 900, { more: true }))).toBe(false);
  });
  it("what came from Deck's copy is followed by what is new", () => {
    expect(readsOn({ start: 0, end: 0 }, chunk(400, 900, { stale: true }))).toBe(true);
    expect(readsOn({ start: 400, end: 900 }, chunk(900, 900))).toBe(false);
  });
  it("a cancelled read is no error", () => {
    expect([isCancelled("cancelled"), isCancelled(new Error("cancelled")), isCancelled("the read was cancelled by the server")]).toEqual([true, true, false]);
  });
});
