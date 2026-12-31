import { describe, expect, it } from "vitest";
import type { UsageReport } from "./usage-rpc";
import { createUsage, type Asked, type Transport } from "./telemetryLoad";

interface Call { server: string; method: string; params: Record<string, unknown>; ticket: string; ok: (v: unknown) => void; fail: (e: string) => void }
function bench() {
  const calls: Call[] = [], cancelled: string[] = [];
  const t: Transport = {
    call: (server, method, params, ticket) => new Promise((ok, no) => calls.push({ server, method, params, ticket, ok, fail: (e) => no(new Error(e)) })),
    cancel: (ticket) => { cancelled.push(ticket); },
  };
  let changes = 0;
  const usage = createUsage(t, () => changes++);
  const settle = () => new Promise((r) => setTimeout(r, 0));
  return { calls, cancelled, usage, settle, changes: () => changes };
}
const nodes = (...ids: string[]): Asked[] => ids.map((id) => ({ id, name: id, down: null }));
const report = (n: number) => ({ store_id: `s${n}`, now: n }) as UsageReport;
const now = (u: ReturnType<typeof createUsage>) => u.shown()?.replies.map((r) => r.report?.now ?? r.error ?? null);
const row = (key: string, n: number) => ({ key, title: null, project: null, first: 0, last: 0, cell: [n] });
const page = (rows: unknown[], next: string | null = null) => ({ header: ["in"], rows, next });

describe("reports", () => {
  it("asks nobody before it is told to, each node once, four at a time", async () => {
    const b = bench();
    expect(b.calls).toEqual([]);
    b.usage.load([0, 1], nodes("a", "b", "c", "d", "e", "f"));
    expect(b.calls.map((c) => c.server)).toEqual(["a", "b", "c", "d"]);
    b.calls[1].ok(report(2));
    await b.settle();
    expect(b.calls.map((c) => c.server)).toEqual(["a", "b", "c", "d", "e"]);
    b.usage.load([0, 1], nodes("a", "b", "c", "d", "e", "f"));
    expect(b.calls).toHaveLength(5);
  });
  it("the old figures stay until the new period's first answer; a late answer of the old one is nobody's", async () => {
    const b = bench();
    b.usage.load([0, 1], nodes("a", "b"));
    b.calls[0].ok(report(1));
    await b.settle();
    expect([now(b.usage), b.usage.stale()]).toEqual([[1, null], false]);
    b.usage.load([5, 6], nodes("a", "b"));
    expect([b.usage.shown()!.edges, b.usage.stale(), b.cancelled]).toEqual([[0, 1], true, [b.calls[1].ticket]]);
    b.calls[1].ok(report(99));
    await b.settle();
    expect(now(b.usage)).toEqual([1, null]);
    b.calls[3].ok(report(7));
    await b.settle();
    expect([b.usage.shown()!.edges, now(b.usage), b.usage.stale(), b.usage.waiting()]).toEqual([[5, 6], [null, 7], false, true]);
  });
  it("when all of a period fail, that is what is shown", async () => {
    const b = bench();
    b.usage.load([0, 1], nodes("a"));
    b.calls[0].ok(report(1));
    await b.settle();
    b.usage.load([5, 6], nodes("a"));
    b.calls[1].fail("gone");
    await b.settle();
    expect([b.usage.stale(), now(b.usage)]).toEqual([false, ["gone"]]);
  });
  it("a node that is back is asked again and its reply replaced whole; the others are left alone", async () => {
    const b = bench(), off = { id: "b", name: "b", down: "offline" };
    b.usage.load([0, 1], [...nodes("a"), off]);
    b.calls[0].ok(report(1));
    await b.settle();
    expect(now(b.usage)).toEqual([1, "offline"]);
    b.usage.load([0, 1], nodes("a", "b"));
    expect(b.calls.map((c) => c.server)).toEqual(["a", "b"]);
    b.calls[1].ok(report(2));
    await b.settle();
    // Away with a report: its figures stay. Back: one new call, one reply.
    b.usage.load([0, 1], [...nodes("a"), off]);
    expect([now(b.usage), b.calls.length]).toEqual([[1, 2], 2]);
    b.usage.load([0, 1], nodes("a", "b"));
    expect([now(b.usage), b.calls.length]).toEqual([[1, 2], 3]);
    b.calls[2].ok(report(3));
    await b.settle();
    expect(now(b.usage)).toEqual([1, 3]);
  });
  it("REFRESH asks every node and keeps each one's figures until the new ones", async () => {
    const b = bench();
    b.usage.load([0, 1], nodes("a", "b"));
    b.calls[0].ok(report(1)); b.calls[1].ok(report(2));
    await b.settle();
    b.usage.load([0, 1], nodes("a", "b"), true);
    expect([now(b.usage), b.usage.waiting(), b.usage.stale()]).toEqual([[1, 2], true, false]);
    b.calls[3].ok(report(4));
    await b.settle();
    expect(now(b.usage)).toEqual([1, 4]);
  });
  it("a closed screen ends its calls and hears nothing more", async () => {
    const b = bench();
    b.usage.load([0, 1], nodes("a"));
    const n = b.changes();
    b.usage.stop();
    b.calls[0].ok(report(1));
    await b.settle();
    expect([b.cancelled, b.changes()]).toEqual([[b.calls[0].ticket], n]);
  });
});

describe("the detail", () => {
  const open = async () => {
    const b = bench();
    b.usage.load([10, 20, 30], nodes("a", "b"));
    b.calls[0].ok(report(1)); b.calls[1].ok(report(2));
    await b.settle();
    b.calls.length = 0;
    return b;
  };
  it("is asked for on opening only, level by level, of the nodes that have it", async () => {
    const b = await open();
    b.usage.toggle("m", ["a", "b"], { model: "x" }, "task");
    expect(b.calls.map((c) => [c.server, c.method, c.params])).toEqual(["a", "b"].map((s) => [s, "detail", { from: 10, to: 30, where: { model: "x" }, limit: 50, by: "task", sort: "tokens" }]));
    b.calls[0].ok(page([row("t1", 9), row("t2", 5)], "2")); b.calls[1].ok(page([row("t3", 7), row("t4", 1)]));
    await b.settle();
    // t4 waits: `a` may have a higher one on its next page.
    expect(b.usage.branch("m")).toMatchObject({ more: true, busy: false, lines: [{ key: "t1", node: "a" }, { key: "t3", node: "b" }, { key: "t2", node: "a" }] });
    b.usage.more("m");
    expect(b.calls.slice(2).map((c) => [c.server, c.params.cursor])).toEqual([["a", "2"]]);
    b.calls[2].ok(page([row("t2", 5), row("t5", 3)]));
    await b.settle();
    expect(b.usage.branch("m")!.lines.map((l) => l.key)).toEqual(["t1", "t3", "t2", "t5", "t4"]);
    b.usage.toggle("m/a|t1", ["a"], { model: "x", task: "t1", stage: "review" }, "call");
    expect([b.calls[3].method, b.calls[3].params]).toEqual(["calls", { from: 10, to: 30, where: { model: "x", task: "t1", stage: "review" }, limit: 50 }]);
  });
  it("closing ends the calls of the row and of all under it", async () => {
    const b = await open();
    b.usage.toggle("m", ["a"], {}, "task");
    b.calls[0].ok(page([row("t", 1)]));
    await b.settle();
    b.usage.toggle("m/a|t", ["a"], { task: "t" }, "session");
    b.usage.toggle("m", ["a"], {}, "task");
    expect([b.usage.branch("m"), b.usage.branch("m/a|t"), b.cancelled]).toEqual([undefined, undefined, [b.calls[1].ticket]]);
  });
  it("what was opened under the old figures closes when the new period's come", async () => {
    const b = await open();
    b.usage.load([40, 50], nodes("a", "b"));
    b.usage.toggle("m", ["a"], {}, "task");
    expect([b.usage.stale(), b.calls[2].params.from]).toEqual([true, 10]);
    b.calls[0].ok(report(5));
    await b.settle();
    expect([b.usage.stale(), b.usage.branch("m"), b.cancelled]).toEqual([false, undefined, [b.calls[2].ticket]]);
    // The second node's reply is of the same period: what is open by then stays.
    b.usage.toggle("m", ["a"], {}, "task");
    b.calls[1].ok(report(6));
    await b.settle();
    expect([b.usage.branch("m")!.busy, b.calls[3].params.from]).toEqual([true, 40]);
  });
  it("a failed page can be asked for again; another metric closes all", async () => {
    const b = await open();
    b.usage.toggle("m", ["a", "b"], {}, "task");
    b.calls[0].fail("lost"); b.calls[1].ok(page([row("t", 1)]));
    await b.settle();
    expect(b.usage.branch("m")).toMatchObject({ error: "lost", lines: [{ key: "t" }] });
    b.usage.more("m");
    expect(b.calls.slice(2).map((c) => c.server)).toEqual(["a"]);
    b.usage.closeDetail("usd");
    expect(b.usage.branch("m")).toBeUndefined();
    b.usage.toggle("m", ["a"], {}, "task");
    expect(b.calls.at(-1)!.params.sort).toBe("est");
  });
  it("a bot's row asks each of its nodes once what its runs were for, beside its tasks; closing drops the answers", async () => {
    const b = await open();
    b.usage.toggle("m", ["a", "b"], { consumer: "construct/x" }, "task", "x");
    expect(b.calls.map((c) => [c.server, c.method])).toEqual([["a", "detail"], ["b", "detail"], ["a", "bot"], ["b", "bot"]]);
    expect(b.calls[2].params).toEqual({ from: 10, to: 30, bot: "x" });
    b.calls[2].ok({ bot: "x" }); b.calls[3].fail("unknown variant `deck.usage.bot`"); b.calls[0].ok(page([row("t", 1)]));
    await b.settle();
    // The tasks do not wait for it, nor fail with it.
    expect(b.usage.branch("m")).toMatchObject({ error: null, lines: [{ key: "t" }], said: [{ node: "a", reply: { bot: "x" } }, { node: "b", error: "unknown variant `deck.usage.bot`" }] });
    b.usage.againBot("m");
    expect(b.calls.slice(4).map((c) => [c.server, c.method])).toEqual([["b", "bot"]]);
    b.usage.toggle("m", ["a", "b"], { consumer: "construct/x" }, "task", "x");
    expect(b.cancelled).toContain(b.calls[4].ticket);
    b.usage.toggle("m", ["a"], { consumer: "construct/y" }, "task", "y");
    b.calls[4].ok({ bot: "x" });
    await b.settle();
    expect(b.usage.branch("m")!.said).toEqual([{ node: "a" }]);
  });
});

describe("what all bots did", () => {
  const bots = (n: number) => ({ store_id: `s${n}`, bots: [], now: n });
  const asked = (b: ReturnType<typeof bench>) => b.calls.filter((c) => c.method === "bots").map((c) => c.server);
  const answer = async (b: ReturnType<typeof bench>, server: string, method: string, v: unknown) => { b.calls.filter((c) => c.server === server && c.method === method).at(-1)!.ok(v); await b.settle(); };
  it("is asked for when somebody looks, once for each report, and never by itself", async () => {
    const b = bench();
    b.usage.load([10, 20, 30], nodes("a", "b"));
    await answer(b, "a", "report", report(1)); await answer(b, "b", "report", report(2));
    expect(asked(b)).toEqual([]);
    b.usage.watchBots(true);
    expect(b.calls.slice(2).map((c) => [c.server, c.method, c.params])).toEqual(["a", "b"].map((s) => [s, "bots", { from: 10, to: 30 }]));
    await answer(b, "a", "bots", bots(1));
    expect(b.usage.bots()).toMatchObject([{ node: "a", reply: { now: 1 } }, { node: "b" }]);
    // Away and back, the same nodes again, time that goes by: nobody is asked.
    b.usage.watchBots(false); b.usage.watchBots(true); b.usage.load([10, 20, 30], nodes("a", "b"));
    await new Promise((r) => setTimeout(r, 30));
    expect(asked(b)).toEqual(["a", "b"]);
    b.usage.stop();
    expect(b.cancelled).toEqual([b.calls[3].ticket]);
  });
  it("REFRESH asks again after each new report, not after an old one; the figures stay until then", async () => {
    const b = bench();
    b.usage.watchBots(true);
    b.usage.load([0, 1], nodes("a", "b"));
    await answer(b, "a", "report", report(1)); await answer(b, "b", "report", report(2));
    await answer(b, "a", "bots", bots(1));
    b.usage.load([0, 1], nodes("a", "b"), true);
    expect(asked(b)).toEqual(["a", "b"]);
    await answer(b, "a", "report", { ...report(1), now: 9 });
    expect([asked(b), b.usage.bots()[0].reply?.now]).toEqual([["a", "b", "a"], 1]);
    await answer(b, "a", "bots", bots(9));
    expect([asked(b), b.usage.bots()[0].reply?.now]).toEqual([["a", "b", "a"], 9]);
  });
  it("another period begins without the old one's, whose late answer is nobody's", async () => {
    const b = bench();
    b.usage.watchBots(true);
    b.usage.load([0, 1], nodes("a"));
    await answer(b, "a", "report", report(1));
    const late = b.calls[1];
    b.usage.load([5, 6], nodes("a"));
    await answer(b, "a", "report", report(2));
    late.ok(bots(1)); await b.settle();
    expect([b.calls.at(-1)!.params, b.usage.bots()]).toMatchObject([{ from: 5, to: 6 }, [{ node: "a", reply: undefined }]]);
  });
  it("two servers over one store count once; who failed is asked again only when told to, who has no report not at all", async () => {
    const b = bench();
    b.usage.watchBots(true);
    b.usage.load([0, 1], [...nodes("a", "twin", "c"), { id: "off", name: "off", down: "offline" }]);
    await answer(b, "a", "report", report(1)); await answer(b, "twin", "report", report(1)); await answer(b, "c", "report", report(3));
    expect(asked(b)).toEqual(["a", "c"]);
    b.calls.find((c) => c.server === "c" && c.method === "bots")!.fail("gone"); await b.settle();
    expect(b.usage.bots()).toMatchObject([{ node: "a" }, { node: "c", error: "gone" }]);
    b.usage.watchBots(true);
    expect(asked(b)).toEqual(["a", "c"]);
    b.usage.againBots();
    expect([asked(b), b.usage.bots()[1].error]).toEqual([["a", "c", "c"], undefined]);
  });
});
