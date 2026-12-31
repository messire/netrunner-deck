/**
 * TELEMETRY beside the server's own answers (#212): `fixtures/usage-task.json` is what deck-usage says of one task and of
 * calls around a change of the clocks (server/crates/deck-usage/src/tests/screen.rs writes it and holds it to the code).
 * What has to come out is worked out here from the calls, not read from the reply.
 */
import { afterEach, describe, expect, it } from "vitest";
import sample from "./fixtures/usage-task.json";
import {
  METRICS, SLICES, atLeast, averageMs, buildView, callLine, columnLabel, edgesOf, exact, figure, notesOf, notesText, overheadOf, restText, rowLine, shareText, sumOf, tokensPerCall, usd, valueOf,
  type Metric, type NodeReply, type Slice, type View,
} from "./telemetry";
import type { UsageCalls, UsageDetail, UsageReport } from "./usage-rpc";

const reply = <T,>(name: keyof typeof sample) => sample[name] as unknown as T;
const node = (name: keyof typeof sample): NodeReply[] => [{ id: "n", name: "node-a", report: reply<UsageReport>(name) }];
const PERIOD = { from: "2026-12-28", to: "2026-12-30" };
const zone = process.env.TZ;
afterEach(() => { if (zone === undefined) delete process.env.TZ; else process.env.TZ = zone; });
/** The columns as Deck asks for them where the clock is `tz`'s. */
const edgesIn = (tz: string, period: { from: string; to: string }) => { process.env.TZ = tz; return edgesOf(period); };

/** `in, out, cr, cw` and millionths of a USD at the list price (Opus 5.6: 4 / 20 / 0.2 / 5 a million, Haiku 5.5: 0.1 / 0.5 / 0.01 / 0.125); null: not known. */
const CALLS: Record<string, { by: string; spent: (number | null)[]; est: number | null; ms: number | null }> = {
  m1: { by: "main", spent: [2, 20, 1000, 300], est: 2108, ms: 1000 },
  m2: { by: "main", spent: [3, 30, 2000, 100], est: 1512, ms: 1000 },
  w1: { by: "worker", spent: [5, 50, 3000, 400], est: 3620, ms: 1000 },
  // It was cut: nobody knows how much it said, nor what it would cost.
  w2: { by: "worker", spent: [9, null, 100, 0], est: null, ms: 1000 },
  n1: { by: "worker", spent: [7, 70, 500, 600], est: 4528, ms: 1000 },
  n2: { by: "worker", spent: [1, 10, 200, 100], est: 744, ms: 1000 },
  r1: { by: "worker", spent: [4, 40, 4000, 500], est: 4116, ms: 1000 },
  r2: { by: "worker", spent: [6, 60, 6000, 50], est: 2674, ms: 1000 },
  b1: { by: "component/slack", spent: [8, 80, 700, 900], est: 160, ms: 700 },
};
/** What the bot's process says beyond its one call. */
const REST = { by: "component/slack", spent: [10, 1, 0, 0], est: 2, ms: null };
const sum = (l: (number | null)[]) => l.reduce<number>((a, n) => a + (n ?? 0), 0);
const spentBy = (m: Metric, by?: string) => {
  const mine = Object.values(CALLS).filter((c) => !by || c.by === by), rest = !by || by === REST.by;
  if (m === "tokens") return sum(mine.flatMap((c) => c.spent)) + (rest ? sum(REST.spent) : 0);
  if (m === "usd") return sum(mine.map((c) => c.est)) + (rest ? REST.est : 0);
  return m === "calls" ? mine.length : sum(mine.map((c) => c.ms));
};
const rows = (v: View, m: Metric) => v.rows.map((r) => [r.key, r.value, shareText(r.share, r.value, v.approx), atLeast(figure(m, r.value), r.gap)]);

describe("one task on the screen is what its calls come to", () => {
  const utc = () => buildView(edgesIn("UTC", PERIOD), node("report UTC"), "consumers", "tokens");
  it("nine calls, 20,866 tokens; the server's list of calls has each once and comes to the same", () => {
    expect(METRICS.map((m) => spentBy(m))).toEqual([20_866, 19_464, 9, 8700]);
    const lines = reply<UsageCalls>("calls").rows.map((c) => callLine("p", "n", c)), listed = lines.filter((l) => !l.rest);
    expect(listed.map((l) => l.key).sort()).toEqual(Object.keys(CALLS).sort());
    for (const l of listed) expect([l.sum.in, l.sum.out, l.sum.cr, l.sum.cw, l.sum.est, l.sum.ms], l.key).toEqual([...CALLS[l.key].spent, CALLS[l.key].est, CALLS[l.key].ms]);
    const [rest] = lines.filter((l) => l.rest);
    expect([lines.length, rest.sum.calls, valueOf(rest.sum, "tokens"), sum(lines.map((l) => valueOf(l.sum, "tokens")))]).toEqual([10, null, 11, utc().value]);
  });
  it("every level of the detail comes to the total", () => {
    for (const by of ["task", "session", "stage"] as const) {
      const d = reply<UsageDetail>(`detail ${by}`), lines = d.rows.map((r) => rowLine("p", "n", by, d.header, r, "tokens"));
      for (const m of METRICS) expect(sum(lines.map((l) => valueOf(l.sum, m))), `${by} ${m}`).toBe(spentBy(m));
    }
  });
  // What each group is, as `consumers`: the rest of the slices split this task no finer than by the bot.
  const GROUPS: Record<Slice, Record<string, string[]>> = {
    nodes: { n: ["main", "worker", "component/slack"] },
    identities: { "acct-a": ["main", "worker"], unknown: ["component/slack"] },
    providers: { claude: ["main", "worker", "component/slack"] },
    models: { "claude-opus-5-6": ["main", "worker"], "claude-haiku-5-5": ["component/slack"] },
    consumers: { worker: ["worker"], main: ["main"], "component/slack": ["component/slack"] },
    sources: { slack: ["main", "worker", "component/slack"] },
  };
  it("six groupings by four metrics: each total, each group and its share", () => {
    const edges = edgesIn("UTC", PERIOD);
    for (const m of METRICS) for (const s of SLICES) {
      const v = buildView(edges, node("report UTC"), s, m), all = spentBy(m);
      expect(v.value, `${s} ${m}`).toBe(all);
      expect(v.columns.map((c) => c.value), `${s} ${m}`).toEqual([0, all, 0]);
      const want = Object.entries(GROUPS[s]).map(([key, of]) => { const n = sum(of.map((by) => spentBy(m, by))); return [key, n, Math.round((n / all) * 100)] as const; }).sort((a, b) => b[1] - a[1]);
      expect(v.rows.map((r) => [r.key, r.value, r.share]), `${s} ${m}`).toEqual(want.map((x) => [...x]));
    }
  });
  it("as it reads by consumer: what is partial says so, with the call that was cut only where it counts", () => {
    const edges = edgesIn("UTC", PERIOD), of = (m: Metric) => { const v = buildView(edges, node("report UTC"), "consumers", m); return [atLeast(figure(m, v.value), v.gap), rows(v, m)]; };
    // The cut call lacks its output and so its price; the bot's rest has no calls and no time.
    expect(of("tokens")).toEqual(["≥ 20.87K", [["worker", 15_712, "~75%", "≥ 15.71K"], ["main", 3455, "~17%", "3.46K"], ["component/slack", 1699, "~8%", "1.70K"]]]);
    expect(of("usd")).toEqual(["≥ $0.02", [["worker", 15_682, "~81%", "≥ $0.02"], ["main", 3620, "~19%", "<$0.01"], ["component/slack", 162, "~1%", "<$0.01"]]]);
    expect(of("calls")).toEqual(["≥ 9", [["worker", 6, "~67%", "6"], ["main", 2, "~22%", "2"], ["component/slack", 1, "~11%", "≥ 1"]]]);
    expect(of("time")).toEqual(["≥ 8.7s", [["worker", 6000, "~69%", "6.0s"], ["main", 2000, "~23%", "2.0s"], ["component/slack", 700, "~8%", "≥ 700ms"]]]);
  });
  it("a subscription: nothing is told as charged, the estimate stands apart and unrounded sums are kept", () => {
    const v = utc();
    expect([v.total.paid, usd(v.total.paid), v.total.est, exact("tokens", v.value!)]).toEqual([null, "—", 19_464, "20,866"]);
    for (const r of v.rows) expect(r.sum.paid, r.key).toBeNull();
    expect(reply<UsageCalls>("calls").rows.every((c) => c.plan === "subscription" && c.paid === null)).toBe(true);
  });
  it("the averages leave out what no call accounts for; the overhead is all but the execution", () => {
    const v = utc(), o = overheadOf(node("report UTC"))!;
    expect([tokensPerCall(v.total), averageMs(v.total), restText(v.total, "tokens")]).toEqual([(20_866 - 11) / 9, 8700 / 9, "11"]);
    // Execution: w1, w2 and n1; the subagent that reviews is a review.
    expect([o.overhead, o.unknown]).toEqual([((20_866 - 4741) / 20_866) * 100, 0]);
    expect(notesText(notesOf(node("report UTC")), "tokens")).toEqual([]);
    const { header, overhead } = reply<UsageReport>("report UTC");
    expect(valueOf(sumOf(header, overhead.known), "tokens")).toBe(16_125);
  });
});

describe("the days are those of the clock on the wall", () => {
  it("nine in the morning in UTC is the evening before in Honolulu: another column, the same total", () => {
    const edges = edgesIn("Pacific/Honolulu", PERIOD);
    expect(edges.map((t) => new Date(t).toISOString())).toEqual(["28", "29", "30", "31"].map((d) => `2026-12-${d}T10:00:00.000Z`));
    for (const m of METRICS) expect(buildView(edges, node("report Pacific/Honolulu"), "nodes", m).columns.map((c) => c.value), m).toEqual([spentBy(m), 0, 0]);
  });
  it.each([
    // The day of the change has 23 hours in spring and 25 in autumn.
    ["spring", { from: "2026-03-28", to: "2026-03-30" }, [24, 23, 24], ["2026-03-27T23:00", "2026-03-28T23:00", "2026-03-29T22:00", "2026-03-30T22:00"], "SUN 29 MAR"],
    ["autumn", { from: "2026-10-24", to: "2026-10-26" }, [24, 25, 24], ["2026-10-23T22:00", "2026-10-24T22:00", "2026-10-25T23:00", "2026-10-26T23:00"], "SUN 25 OCT"],
  ] as const)("Berlin in %s: one call before the day of the change, two on it, three after it", (name, period, hours, utc, label) => {
    const edges = edgesIn("Europe/Berlin", period);
    expect(edges.map((t) => new Date(t).toISOString().slice(0, 16))).toEqual([...utc]);
    expect(edges.slice(1).map((t, i) => (t - edges[i]) / 3_600_000)).toEqual([...hours]);
    const v = buildView(edges, node(`report Europe/Berlin ${name}`), "models", "calls");
    expect([v.columns.map((c) => c.value), v.value, columnLabel(v.columns[1])]).toEqual([[1, 2, 3], 6, label]);
    // The data begin in the first of them: it may lack something, the others do not.
    expect([v.since, v.columns.map((c) => [c.gap, c.noData])]).toEqual([edges[1] - 60_000, [[true, false], [false, false], [false, false]]]);
    expect(buildView(edges, node(`report Europe/Berlin ${name}`), "models", "tokens").columns.map((c) => c.value)).toEqual([1111, 2222, 3333]);
  });
});
