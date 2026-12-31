import { describe, expect, it } from "vitest";
import sample from "./fixtures/usage-rpc.json";
import { telemetryNodes, telemetryScene } from "./standin-telemetry";
import {
  GAP_FIELDS, METRICS, SLICES, atLeast, averageMs, axisLabel, axisOf, blocksLit, buildView, callLine, columnLabel, daysIn, duration, edgesOf, exact, gapOf, lastDays, mergePages, midnight, nextOf, notesOf, notesText, overheadOf,
  periodLabel, restText, rowLine, shareText, shares, shifted, sumOf, tickLabel, tokens, tokensPerCall, usd, validPeriod, valueOf, whereOf, type Line, type NodeReply, type Page,
} from "./telemetry";
import { USAGE_HEADER, type UsageCalls, type UsageCoverage, type UsageDetail, type UsageReport } from "./usage-rpc";

const WEEK = { from: "2026-12-21", to: "2026-12-27" };
const EDGES = edgesOf(WEEK);
const M = 1_000_000;
const NODES = telemetryNodes();
async function demo(kinds = "nodes", edges = EDGES): Promise<NodeReply[]> {
  (globalThis as { window?: unknown }).window ??= {};
  const ask = telemetryScene(kinds);
  return Promise.all(NODES.map(async (n) => ({ ...n, report: await ask(n.id, "report", { edges }) as UsageReport })));
}
const clone = <T,>(x: T): T => JSON.parse(JSON.stringify(x));
const withCoverage = (r: NodeReply, c: Partial<UsageCoverage>): NodeReply => { const x = clone(r); Object.assign(x.report!.coverage, c); return x; };
const report = sample["deck.usage.report"] as unknown as UsageReport;
const [d0, d1] = report.buckets.length === 2 ? [report.coverage.from!, report.now] : [0, 0];
const sampleEdges = [d0, (d0 + d1) / 2, d1];

describe("the demo week of the issue", () => {
  it("24.80M: rows 12.40 / 6.20 / 3.72 / 2.48M are 50 / 25 / 15 / 10 %, the columns add up to the total", async () => {
    const v = buildView(EDGES, await demo(), "nodes", "tokens");
    expect(v.rows.map((r) => [tokens(r.value, M), shareText(r.share, r.value, v.approx)])).toEqual([["12.40M", "50%"], ["6.20M", "25%"], ["3.72M", "15%"], ["2.48M", "10%"]]);
    expect(v.columns.map((c) => tokens(c.value, M))).toEqual(["2.60M", "4.20M", "1.80M", "3.20M", "5.60M", "4.00M", "3.40M"]);
    expect(v.value).toBe(24.8 * M);
    expect(v.columns.reduce((a, c) => a + c.value!, 0)).toBe(v.value);
    expect(v.columns[4].sum.calls).toBe(1284);
    expect([v.gap, v.approx, v.missing, v.since]).toEqual([false, false, [], null]);
    expect(["in", "out", "cr", "cw"].map((k) => tokens(v.rows[0].sum[k as "in"], M))).toEqual(["3.20M", "1.20M", "7.00M", "1.00M"]);
  });
  it("six slices and four metrics keep the total, in rows and in columns", async () => {
    const replies = await demo();
    for (const m of METRICS) for (const s of SLICES) {
      const v = buildView(EDGES, replies, s, m);
      expect(v.value, m).toBeGreaterThan(0);
      expect(v.rows.reduce((a, r) => a + (r.value ?? 0), 0), `${s} ${m}`).toBe(v.value);
      expect(v.columns.reduce((a, c) => a + (c.value ?? 0), 0), `${s} ${m}`).toBe(v.value);
      expect(v.rows.reduce((a, r) => a + r.share!, 0), `${s} ${m}`).toBe(100);
      expect(v.rows.map((r) => r.value!)).toEqual(v.rows.map((r) => r.value!).sort((a, b) => b - a));
    }
  });
  it("one store behind two servers counts once", async () => {
    const all = await demo();
    const v = buildView(EDGES, [...all, { ...all[0], id: "other-session", name: "again" }], "nodes", "tokens");
    expect([v.rows.length, v.value, v.answered]).toEqual([4, 24.8 * M, 4]);
  });
});

describe("the server's sample (src/fixtures/usage-rpc.json)", () => {
  const one: NodeReply[] = [{ id: "n", name: "node", report }];
  it("is read by the reply's own header; a figure nobody knows is not 0", () => {
    expect(report.header).toEqual([...USAGE_HEADER]);
    const v = buildView(sampleEdges, one, "providers", "tokens");
    expect(v.value).toBe(1237 + 1984 + 70000 + 15300);
    // `other` here is a provider's name, not the fold of the rest.
    expect(v.rows.map((r) => [r.key, r.kind, r.value, r.sum.in, r.gap])).toEqual([["claude", "group", 88401, 1237, true], ["other", "group", 120, null, true]]);
    expect(buildView(sampleEdges, one, "providers", "usd").rows.map((r) => [usd(r.value), usd(r.sum.paid)])).toEqual([["$0.10", "—"], ["—", "<$0.01"]]);
    const swapped = clone(report);
    swapped.header.reverse(); swapped.total.reverse();
    expect(valueOf(sumOf(swapped.header, swapped.total), "tokens")).toBe(v.value);
  });
  it("what no call accounts for is in the total and in no average", () => {
    const main = sumOf(report.header, report.groups.consumers.rows.find((g) => g.key === "main")!.cell);
    expect(valueOf(main, "tokens")).toBe(25534);
    expect(tokensPerCall(main)).toBe(25534 - 1222);
    expect(averageMs(main)).toBe(5200);
    expect(averageMs({ ...main, ms: 6000, rest_ms: 800 })).toBe(5200);
    expect(tokensPerCall({ ...main, calls: 0 })).toBeNull();
  });
  it("overhead leaves the unknown part out and says it", () => {
    const o = overheadOf(one)!;
    const known = valueOf(sumOf(report.header, report.overhead.known), "tokens")!, unknown = valueOf(sumOf(report.header, report.overhead.unknown), "tokens")!;
    expect(o.overhead).toBeCloseTo((known / 88521) * 100, 6);
    expect(o.unknown).toBeCloseTo((unknown / 88521) * 100, 6);
    expect(o.stages.map((s) => s.stage)).toEqual(["execution", "coordination", "review", "recheck", "monitoring", "unknown"]);
  });
  it("a line of the detail and of a call", () => {
    const d = sample["deck.usage.detail"] as unknown as UsageDetail, c = sample["deck.usage.calls"] as unknown as UsageCalls;
    expect(rowLine("p", "n", "session", d.header, d.rows[0], "tokens")).toMatchObject({ id: `p/n|${d.rows[0].key}`, title: "Demo task", project: "demo", order: 62867 });
    const rest = callLine("p", "n", c.rows[1]), cut = callLine("p", "n", c.rows[0]);
    expect([rest.rest, rest.sum.calls, valueOf(rest.sum, "tokens")]).toEqual([true, null, 1222]);
    expect([cut.sum.in, cut.sum.gaps.tokens, cut.sum.gaps.usd, cut.sum.gaps.time]).toEqual([null, true, true, false]);
  });
});

describe("gaps are never hidden", () => {
  it("each field of the coverage counts for the metrics it touches", async () => {
    const [node] = await demo(), c = node.report!.coverage;
    for (const m of METRICS) expect(gapOf(c, m, EDGES[0]), m).toBe(false);
    const cell = sumlessCell(5);
    const cases: [Partial<UsageCoverage>, string][] = [
      [{ importing: true }, "tokens usd calls time"], [{ behind: 1 }, "tokens usd calls time"], [{ undecided: 1 }, ""], [{ bad_lines: 1 }, "tokens usd calls time"],
      [{ from: EDGES[2] }, "tokens usd calls time"], [{ from: null }, "tokens usd calls time"], [{ no_total: 1 }, "tokens usd"], [{ history_gap: cell }, "tokens usd"], [{ unsettled: cell }, "tokens usd"],
      [{ unlisted: { compact: 1, requests: 0 } }, "calls time"], [{ unlisted: { compact: 0, requests: 2 } }, "calls time"],
      [{ foreign: 9 }, ""], [{ rest: cell }, ""], [{ incomplete: 3 }, ""], [{ history_gap: sumlessCell(0) }, ""],
    ];
    for (const [part, want] of cases) expect(METRICS.filter((m) => gapOf({ ...c, ...part }, m, EDGES[0])).join(" "), JSON.stringify(part)).toBe(want);
    expect(Object.keys(GAP_FIELDS)).toEqual([...METRICS]);
  });
  it("a node with a gap: ≥ on the total and on its row, ~ on every share", async () => {
    const all = await demo();
    const v = buildView(EDGES, [all[0], withCoverage(all[1], { importing: true }), all[2], all[3]], "nodes", "tokens");
    expect([v.gap, v.approx, v.rows.map((r) => r.gap), v.columns.every((c) => c.gap)]).toEqual([true, true, [false, true, false, false], true]);
    expect(atLeast(tokens(v.value, M), v.gap)).toBe("≥ 24.80M");
    expect(v.rows.map((r) => shareText(r.share, r.value, v.approx))).toEqual(["~50%", "~25%", "~15%", "~10%"]);
    // In another slice nobody knows which group it hides.
    expect(buildView(EDGES, [all[0], withCoverage(all[1], { importing: true })], "models", "tokens").rows.every((r) => r.gap)).toBe(true);
  });
  it("a node that failed or has not answered: the others' figures with ≥, and its name", async () => {
    const all = await demo();
    const v = buildView(EDGES, [all[0], { ...NODES[1], error: "no answer" }, { ...NODES[2] }], "nodes", "tokens");
    expect([v.missing, v.waiting, v.gap, v.rows.length, v.value]).toEqual([[{ name: "node-b", error: "no answer" }], ["node-c"], true, 1, 12.4 * M]);
    expect(v.rows[0].gap).toBe(false);
  });
  it("data that begins within the period: the columns before it have none, the one it begins in is ≥, later ones are whole", async () => {
    const [node] = await demo();
    const v = buildView(EDGES, [withCoverage(node, { from: EDGES[2] + 1 })], "nodes", "tokens");
    expect(v.columns.map((c) => c.noData)).toEqual([true, true, false, false, false, false, false]);
    expect(v.columns.map((c) => c.gap)).toEqual([true, true, true, false, false, false, false]);
    expect([v.since, v.gap, v.rows[0].gap]).toEqual([EDGES[2] + 1, true, true]);
  });
  it("incomplete calls touch only the group and the column that hold them", async () => {
    const all = await demo(), x = clone(all[0]), at = USAGE_HEADER.indexOf("no_cw");
    x.report!.total[at] = 1; x.report!.buckets[3][at] = 1; x.report!.groups.models.rows[1].cell[at] = 1;
    const v = buildView(EDGES, [x], "models", "tokens");
    expect(v.rows.map((r) => r.gap)).toEqual([false, true, false, false]);
    expect(v.columns.map((c) => c.gap)).toEqual([false, false, false, true, false, false, false]);
    expect(v.gap && v.approx).toBe(true);
    expect(buildView(EDGES, [x], "models", "calls").gap).toBe(false);
  });
  it("a group another node may hold in its `other` is ≥; unknown stays a group of its own, `other` stands last", async () => {
    const all = await demo(), many = await demo("many");
    const v = buildView(EDGES, [all[0], many[1]], "models", "tokens");
    expect(v.rows.find((r) => r.key === "claude-opus-5")!.gap).toBe(true);
    expect(v.rows.at(-1)!.kind).toBe("other");
    expect(buildView(EDGES, all, "identities", "tokens").rows.find((r) => r.kind === "unknown")!.value).toBeGreaterThan(0);
  });
  it("a node with nothing yet has no data, in no column; beside others it leaves a gap", async () => {
    const all = await demo(), nothing = withCoverage((await demo("empty"))[1], { from: null });
    const alone = buildView(EDGES, [nothing], "nodes", "tokens");
    expect([alone.columns.every((c) => c.noData), alone.gap, alone.since]).toEqual([true, true, null]);
    const v = buildView(EDGES, [all[0], nothing], "nodes", "tokens");
    expect([v.columns.some((c) => c.noData), v.gap, v.value]).toEqual([false, true, 12.4 * M]);
  });
  it("the part no call accounts for: a gap of CALLS, of TIME and USD where it did not say them; named in each metric", () => {
    const cell = (part: Partial<Record<(typeof USAGE_HEADER)[number], number>>) => USAGE_HEADER.map((h) => part[h] ?? 0);
    const sum = (part: Parameters<typeof cell>[0]) => sumOf(USAGE_HEADER, cell({ in: 5000, calls: 2, ...part }));
    const bare = sum({ rest: 1200 }), told = sum({ rest: 1200, rest_ms: 8200, rest_est: 30_000 }), no = sum({});
    expect([bare, told, no].map((s) => METRICS.filter((m) => s.gaps[m]).join(" "))).toEqual(["usd calls time", "calls", ""]);
    expect(METRICS.map((m) => restText(bare, m))).toEqual(["1.20K", "1.20K", "1.20K", "1.20K"]);
    expect(METRICS.map((m) => restText(told, m))).toEqual(["1.20K", "$0.03", "1.20K", "8.2s"]);
    expect(restText(no, "tokens")).toBeNull();
  });
  it("what the nodes lack is named, amounts and all; a node behind two servers once", async () => {
    const all = await demo(), cell = USAGE_HEADER.map((h) => (h === "in" ? 500_000 : h === "est" ? 2_500_000 : 0));
    const a = withCoverage(all[0], { importing: true, behind: 2, undecided: 1, history_gap: cell, unlisted: { compact: 1, requests: 2 } }), b = withCoverage(all[1], { behind: 1, no_total: 1, history_gap: cell, unsettled: cell, bad_lines: 4 });
    const n = notesOf([a, b, { ...a, id: "again" }, { id: "x", name: "x", error: "gone" }]);
    expect(notesText(n, "tokens")).toEqual([
      "old conversations are still being read: node-a", "3 files not read to the end yet", "4 lines could not be read", "1 process ended without a total", "1 conversation that may not be Deck's, not counted",
      "not in the total: 1.00M of old conversations", "not in the total: 500.00K not proven",
    ]);
    expect(notesText(n, "usd").slice(-2)).toEqual(["not in the total: $5.00 of old conversations", "not in the total: $2.50 not proven"]);
    expect(notesText(n, "calls")).toContain("3 requests not counted as calls");
    expect(notesText(n, "time").at(-1)).toBe("not in the total: 500.00K TOKENS not proven");
    expect(notesText(notesOf(all), "calls")).toEqual([]);
  });
  it("how much is known of whose it is, and why the rest is not; a node that does not say is left out", () => {
    const node = (id: string, change: (r: UsageReport) => void): NodeReply => { const r = clone(report); r.store_id = id; change(r); return { id, name: id, report: r }; };
    const a = node("a", () => {});
    expect(notesText(notesOf([a]), "usd").slice(-2)).toEqual(["known, by calls / tokens: consumer 100% / 100%, task 100% / 98%, stage 100% / 98%", "unknown: 1,222 tokens not listed by call"].map((t) => t.replace("1,222", tokens(1222))));
    const old = node("b", (r) => { delete r.coverage.attribution; });
    expect(notesOf([a, old]).whose).toEqual(notesOf([a]).whose);
    // One call of the second node is from before the notes: it lacks all three.
    const c = node("c", (r) => { const w = r.coverage.attribution!; for (const k of ["consumer", "task", "stage"] as const) { w[k].calls -= 1; w[k].tokens -= 1000; } w.unknown.before = { calls: 1, tokens: 1000 }; });
    expect(notesText(notesOf([a, c]), "calls").slice(-2)).toEqual([
      "known, by calls / tokens: consumer 90% / 99%, task 90% / 98%, stage 90% / 98%", `unknown: 1 call (${tokens(1000)} tokens) from before notes were kept, ${tokens(2444)} tokens not listed by call`,
    ]);
    const all = node("d", (r) => { const w = r.coverage.attribution!; w.task = w.stage = w.consumer; w.unknown.rest = { calls: 0, tokens: 0 }; });
    expect(notesText(notesOf([all]), "tokens").some((t) => t.startsWith("known"))).toBe(false);
  });
  it("no calls is 0, not unknown", async () => {
    const v = buildView(EDGES, await demo("empty"), "nodes", "tokens");
    expect([v.value, v.gap, v.rows[0].share]).toEqual([0, false, null]);
  });
});
const sumlessCell = (n: number) => USAGE_HEADER.map((_, i) => (i === 0 ? n : 0));

describe("shares", () => {
  it("add up to 100 only when nothing is missing", () => {
    expect(shares([1, 1, 1], 3, true)).toEqual([34, 33, 33]);
    expect(shares([1, 1, 1], 3, false)).toEqual([33, 33, 33]);
    expect(shares([995, 5], 1000, true)).toEqual([100, 0]);
    expect(shares([1, null], 1, true)).toEqual([100, null]);
    expect(shares([0], 0, true)).toEqual([null]);
    expect([shareText(0, 5, false), shareText(0, 0, false), shareText(null, null, true)]).toEqual(["<1%", "0%", "—"]);
  });
});

describe("the period", () => {
  it("local days, seven by default, moved by their own length", () => {
    expect(lastDays(7, new Date(2026, 11, 27, 15))).toEqual(WEEK);
    expect(shifted(WEEK, -1)).toEqual({ from: "2026-12-14", to: "2026-12-20" });
    const now = new Date(2026, 11, 29, 12);
    // Never beyond today, and as long as before.
    expect(shifted(WEEK, 1, now)).toEqual({ from: "2026-12-23", to: "2026-12-29" });
    expect(shifted({ from: "2026-12-14", to: "2026-12-20" }, 1, now)).toEqual(WEEK);
    expect(shifted({ from: "2026-02-27", to: "2026-03-01" }, 1, now)).toEqual({ from: "2026-03-02", to: "2026-03-04" });
    expect([periodLabel(WEEK), periodLabel({ from: "2026-11-29", to: "2026-12-05" }), periodLabel({ from: "2026-12-29", to: "2027-01-04" }), periodLabel({ from: "2026-12-27", to: "2026-12-27" })])
      .toEqual(["21 – 27 DEC 2026", "29 NOV – 5 DEC 2026", "29 DEC 2026 – 4 JAN 2027", "27 DEC 2026"]);
  });
  it("a column begins at each local midnight, over a change of the clocks too", () => {
    // Both weeks in which the clocks change somewhere; whatever the zone here, each bound is a midnight.
    for (const p of [{ from: "2026-03-23", to: "2026-04-05" }, { from: "2026-10-19", to: "2026-11-08" }]) {
      const e = edgesOf(p);
      expect(e.length).toBe(daysIn(p) + 1);
      e.forEach((t, i) => { const d = new Date(t); expect([d.getHours(), d.getMinutes(), t]).toEqual([0, 0, midnight(p.from, i).getTime()]); });
    }
  });
  it("above 45 days the columns are weeks, 93 at most", () => {
    const at = (n: number) => edgesOf({ from: "2026-01-01", to: `${midnight("2026-01-01", n - 1).getFullYear()}-${String(midnight("2026-01-01", n - 1).getMonth() + 1).padStart(2, "0")}-${String(midnight("2026-01-01", n - 1).getDate()).padStart(2, "0")}` }).length - 1;
    expect([at(1), at(45), at(46), at(400)]).toEqual([1, 45, 7, 58]);
    const [a, b] = edgesOf({ from: "2026-10-01", to: "2026-12-27" });
    expect([tickLabel({ from: a, to: b }, true), columnLabel({ from: a, to: b }), tickLabel({ from: EDGES[0], to: EDGES[1] }, false), columnLabel({ from: EDGES[4], to: EDGES[5] })]).toEqual(["1 OCT", "1 – 7 OCT", "MON 21", "FRI 25 DEC"]);
  });
  it("refuses a period turned round, too long or half written", () => {
    expect([WEEK, { from: "2026-12-27", to: "2026-12-21" }, { from: "2024-01-01", to: "2026-01-01" }, { from: "", to: "2026-12-21" }].map(validPeriod)).toEqual([true, false, false, false]);
  });
});

describe("figures and the axis", () => {
  it("one unit for a table; nothing that was spent reads as 0", () => {
    expect([tokens(280_000, M), tokens(12, M), tokens(0, M), tokens(null), tokens(999)]).toEqual(["0.28M", "12", "0.00M", "—", "999"]);
    expect([exact("tokens", 5.6 * M), exact("tokens", 5_603_211), exact("calls", 1284)]).toEqual(["5.60M", "5,603,211", "1,284"]);
    expect([usd(1_234_567_890), usd(100), usd(0), usd(null)]).toEqual(["$1,234.57", "<$0.01", "$0.00", "—"]);
    expect([duration(450), duration(8200), duration(59_990), duration(125_000), duration(7_260_000), duration(null)]).toEqual(["450ms", "8.2s", "1m 00s", "2m 05s", "2h 01m", "—"]);
  });
  it("round steps, the highest column inside", () => {
    const { top, ticks } = axisOf("tokens", 5.6 * M);
    expect([top, ticks.map((t) => axisLabel("tokens", t, top))]).toEqual([6 * M, ["0M", "1M", "2M", "3M", "4M", "5M", "6M"]]);
    for (const m of METRICS) for (const v of [0, 1, 3, 7, 999, 1284, 45_000, 3_700_000, 86_400_000, 9_100_000_000]) {
      const a = axisOf(m, v);
      expect(a.top, `${m} ${v}`).toBeGreaterThanOrEqual(v);
      expect(a.ticks.length, `${m} ${v}`).toBeLessThanOrEqual(7);
      expect(new Set(a.ticks.map((t) => axisLabel(m, t, a.top))).size, `${m} ${v}`).toBe(a.ticks.length);
    }
  });
  it("whole blocks: one at least for anything, none for nothing", () => {
    expect([blocksLit(5.6 * M, 6 * M, 30), blocksLit(1, 6 * M, 30), blocksLit(0, 6 * M, 30), blocksLit(null, 6 * M, 30), blocksLit(6 * M, 6 * M, 30)]).toEqual([28, 1, 0, 0, 30]);
  });
});

describe("pages of several nodes", () => {
  const line = (id: string, order: number) => ({ id, order }) as Line;
  const page = (cursor: string | null, ...orders: number[]): Page => ({ cursor, lines: orders.map((o) => line(`${cursor}${o}`, o)) });
  it("a line waits while another node may still have a higher one", () => {
    const a = page("a", 90, 50), b = page("b", 80, 20), done = page(null, 60, 10);
    expect(mergePages([a, b, done]).lines.map((l) => l.order)).toEqual([90, 80, 60, 50]);
    expect(nextOf([a, b, done])).toEqual([0]);
    expect(mergePages([page(null, 90, 50), page(null, 80, 20)])).toMatchObject({ more: false, lines: [{ order: 90 }, { order: 80 }, { order: 50 }, { order: 20 }] });
  });
  it("a group is asked for by the key the node gave it", () => {
    expect([whereOf("nodes", "x"), whereOf("models", "m"), whereOf("identities", "unknown")]).toEqual([{}, { model: "m" }, { identity: "unknown" }]);
  });
});
