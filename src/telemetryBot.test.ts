/** What a bot's spend was for (#219): the server's sample and made-up nodes, worked out by hand. */
import { describe, expect, it } from "vitest";
import sample from "./fixtures/usage-rpc.json";
import { figure, valueOf } from "./telemetry";
import { botFacts, botLineText, botLines, botSum, costPerResult, type BotReply } from "./telemetryBot";
import { USAGE_HEADER, type UsageBot, type UsageBotRow } from "./usage-rpc";

const cell = (part: Partial<Record<(typeof USAGE_HEADER)[number], number | null>>) => USAGE_HEADER.map((h) => (h in part ? part[h]! : 0));
const FROM = 1000;
const row = (why: UsageBotRow["why"], out: UsageBotRow["out"], runs: number, est: number | null, o: Partial<UsageBotRow> = {}): UsageBotRow => ({ why, out, runs, asked: runs, again: false, cell: cell({ in: 10 * runs, cr: 80 * runs, cw: 10 * runs, calls: runs, est }), ...o });
const said = (node: string, o: Partial<UsageBot> = {}): BotReply => ({
  node, reply: {
    v: 1, store_id: `store-${node}`, now: 9000, header: [...USAGE_HEADER], bot: "bot-0a1b2c3d", name: "Atlas", since: 500, looks: 96, results: 2, untied: cell({}),
    total: cell({ in: 100, out: 100, cr: 700, cw: 200, calls: 10, est: 6_000_000 }),
    rows: [row("time", "nothing", 6, 2_000_000), row("event", "confirmed", 2, 3_000_000), row("event", "failed", 1, 500_000), row("time", "said", 1, 500_000)], ...o,
  },
});
const facts = (...r: BotReply[]) => botFacts(botSum(r, FROM), "21 – 27 DEC 2026").map((f) => `${f.head}: ${f.figure}${f.more && ` (${f.more})`}`);
const cost = (...r: BotReply[]) => costPerResult(botSum(r, FROM));

describe("the summary", () => {
  it("runs, what asked no model, what changed nothing, and the cost of a result with both its numbers", () => {
    expect(facts(said("a"))).toEqual([
      "TIMES IT RAN: 10 (10 asked the model)", "CHECKS WITHOUT A MODEL: 96", "NOTHING NEW: 60% (6 of 10 finished runs · 6 asked the model · $2.00)", "CONFIRMED RESULTS: 2",
      "COST OF A RESULT: $3.00 (= $6.00 / 2 confirmed, 21 – 27 DEC 2026, with checks and retries)", "CACHE READ: 64% (of all tokens · 70% of what was read in)",
    ]);
  });
  it("several nodes: costs and results are added before they are divided, a line for each cause and outcome", () => {
    const s = botSum([said("a"), said("b", { results: 1, total: cell({ in: 1, est: 3_000_000 }) })], FROM);
    expect(costPerResult(s)).toEqual({ cost: 3_000_000, gap: false });
    expect([s.lines.length, s.lines[0].runs, s.looks, s.results]).toEqual([4, 12, 192, 3]);
  });
  it("no result, or only the bot's own word: no data, and why", () => {
    expect(cost(said("a", { results: 0, rows: [row("time", "nothing", 6, 1)] }))).toEqual({ why: "no confirmed result" });
    expect(cost(said("a", { results: 0 }))).toEqual({ why: "it only reports its results itself, nothing confirms them" });
    expect(facts(said("a", { results: 0 }))[4]).toBe("COST OF A RESULT: no data (it only reports its results itself, nothing confirms them)");
  });
  it("notes that begin within the period, on any node, or not at all: no cost, and counts that may be too low", () => {
    expect(cost(said("a"), said("b", { since: FROM + 1 }))).toEqual({ why: expect.stringContaining("only since") });
    expect(cost(said("a", { since: FROM }))).toMatchObject({ cost: 3_000_000 });
    const none = said("a", { since: null, rows: [], results: 0, looks: 0 });
    expect(cost(none)).toEqual({ why: "outcomes are not noted yet" });
    expect(facts(none).slice(0, 4)).toEqual(["TIMES IT RAN: no data", "CHECKS WITHOUT A MODEL: no data", "NOTHING NEW: no data", "CONFIRMED RESULTS: no data"]);
    expect(facts(said("a"), said("b", { since: FROM + 1 }))[0]).toMatch(/^TIMES IT RAN: ≥ 20/);
  });
  it("some price missing: at least; none known: no data", () => {
    expect(facts(said("a", { total: cell({ est: 6_000_000, no_est: 1 }) }))[4]).toContain("≥ $3.00 (= ≥ $6.00 / 2");
    expect(cost(said("a", { total: cell({ est: null, no_est: 3 }) }))).toEqual({ why: "no price is known" });
  });
  it("runs that go on or whose outcome nobody knows are in no share, and are told", () => {
    const s = facts(said("a", { rows: [row("time", "nothing", 1, 5), row("event", "confirmed", 1, 5), row("event", "running", 1, 5), row(null, "unknown", 2, 5)] }));
    expect([s[0], s[2]]).toEqual(["TIMES IT RAN: 5 (5 asked the model · outcome of 2 unknown)", "NOTHING NEW: 50% (1 of 2 finished runs · 1 asked the model · <$0.01)"]);
  });
  it("a node that failed, or has yet to answer, is named; without it nothing is divided, and the counts are at least so high", () => {
    const failed = { node: "b", error: "unknown variant `deck.usage.bot`" };
    for (const other of [failed, { node: "c" }]) {
      expect(cost(said("a"), other)).toEqual({ why: "not every node said what its runs were for" });
      expect(facts(said("a"), other).slice(0, 5)).toEqual([
        "TIMES IT RAN: ≥ 10 (10 asked the model)", "CHECKS WITHOUT A MODEL: ≥ 96", expect.stringMatching(/^NOTHING NEW: ~60%/), "CONFIRMED RESULTS: ≥ 2", "COST OF A RESULT: no data (not every node said what its runs were for)",
      ]);
    }
    expect(botSum([said("a"), failed, { node: "c" }], FROM)).toMatchObject({ answered: 1, waiting: true, failed: [failed] });
  });
  it("what the screen knows to be missing holds for the cost too: calls that were not counted, a node that is away", () => {
    const s = botSum([said("a")], FROM);
    expect(costPerResult(s, { away: false, usd: true })).toEqual({ cost: 3_000_000, gap: true });
    expect(costPerResult(s, { away: true, usd: false })).toEqual({ why: "not every node said what its runs were for" });
  });
  it("what a program found afterwards is a result; the cost comes only once every report is confirmed, else the reasons", () => {
    const by = (proofs: Record<string, number>, o: Partial<UsageBot> = {}) => said("a", { results: 0, proofs, ...o });
    expect(facts(by({ there: 3 })).slice(3, 5)).toEqual(["CONFIRMED RESULTS: 3 (3 found afterwards)", "COST OF A RESULT: $2.00 (= $6.00 / 3 confirmed, 21 – 27 DEC 2026, with checks and retries)"]);
    expect(cost(by({ there: 1 }, { results: 2 }))).toEqual({ cost: 2_000_000, gap: false });
    expect(facts(by({ missing: 1, waiting: 2, there: 3 })).slice(3, 5)).toEqual([
      "CONFIRMED RESULTS: 3 (3 found afterwards · 2 still being checked · 1 reported but not there)",
      "COST OF A RESULT: no data (not every result is confirmed: 2 still being checked · 1 reported but not there)",
    ]);
    for (const code of ["waiting", "missing", "foreign", "timeout", "denied", "source", "unclear", "none", "later_word"]) expect(cost(by({ there: 3, [code]: 1 })), code).toEqual({ why: expect.stringMatching(/^not every result is confirmed: 1 ./) });
    // Every try that was paid for stays in the cost, a failed one too.
    expect(cost(by({ there: 1 }))).toEqual({ cost: 6_000_000, gap: false });
  });
  it("a node whose bot nobody looks after, beside one where a program does: its reports are open", () => {
    const with_ = said("a", { results: 0, proofs: { there: 3 }, rows: [row("event", "said", 3, 1)] });
    expect(cost(with_, said("b"))).toEqual({ why: "not every result is confirmed: 1 run that nothing checks" });
    expect(cost(with_, said("b", { rows: [row("event", "confirmed", 2, 1), row("service", "said", 1, 1)] }))).toMatchObject({ gap: false });
    expect(botSum([with_, said("b")], FROM)).toMatchObject({ results: 5, proofs: { there: 3, none: 1 } });
  });
  it("the server's sample with proofs", () => {
    const reply = sample["deck.usage.bot, looked after"] as unknown as UsageBot;
    expect(facts({ node: "a", reply })[3]).toContain("3 (3 found afterwards · 1 still being checked · 1 reported but not there)");
  });
});

describe("the lines", () => {
  it("only a look that changed nothing is watching, not every run by timer", () => {
    const by = (r: UsageBotRow) => botLineText(botSum([said("a", { rows: [r] })], FROM).lines[0]);
    expect(by(row("time", "nothing", 6, 1))).toEqual({ name: "ON SCHEDULE · NOTHING NEW", note: "monitoring · 6 runs · 6 asked the model" });
    expect(by(row("time", "said", 1, 1)).note).not.toContain("monitoring");
    expect(by(row("event", "confirmed", 1, 1, { again: true })).name).toBe("ON AN EVENT · RETRY · CONFIRMED");
    expect(by(row(null, "unknown", 1, 1)).name).toBe("CAUSE UNKNOWN · OUTCOME UNKNOWN");
  });
  it("the server's sample: lines and what is tied to no run are the total, in every figure", () => {
    const reply = sample["deck.usage.bot"] as unknown as UsageBot;
    const s = botSum([{ node: "a", reply }], 0);
    for (const k of ["in", "out", "cr", "cw", "calls", "ms", "est", "rest"] as const) expect([...s.lines.map((l) => l.sum), s.untied!].reduce((a, x) => a + (x[k] ?? 0), 0), k).toBe(s.total[k]);
    const sorted = botLines(s, "usd").map((l) => valueOf(l.sum, "usd") ?? -1);
    expect(sorted).toEqual([...sorted].sort((a, b) => b - a));
    expect(figure("usd", s.total.est)).toBe("$3.00");
    // Its notes begin after 0, so nothing is divided; from then on they are whole.
    expect("why" in costPerResult(s)).toBe(true);
    expect(costPerResult(botSum([{ node: "a", reply }], reply.since!))).toEqual({ cost: 2_996_000 / 6, gap: true });
  });
});
