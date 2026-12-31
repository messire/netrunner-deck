/** Bots worth a look (#225): made-up nodes worked out by hand, each threshold on both its sides, and the server's sample. */
import { describe, expect, it } from "vitest";
import sample from "./fixtures/usage-rpc.json";
import { telemetryScene } from "./standin-telemetry";
import { valueOf } from "./telemetry";
import { botSum } from "./telemetryBot";
import { WASTE, wasteNames, wasteOf, type BotsReply } from "./telemetryWaste";
import { USAGE_HEADER, type UsageBot, type UsageBotPart, type UsageBotRow, type UsageBots } from "./usage-rpc";

const H = 3600_000, D = 24 * H, FROM = 1000 * D, WEEK = { from: FROM, to: FROM + 7 * D };
const cell = (part: Partial<Record<(typeof USAGE_HEADER)[number], number | null>>) => USAGE_HEADER.map((h) => (h in part ? part[h]! : 0));
const row = (out: UsageBotRow["out"], runs: number, o: Partial<UsageBotRow> & { est?: number | null; no_est?: number } = {}): UsageBotRow => {
  const { est = runs * 1000, no_est = 0, ...rest } = o;
  return { why: "time", out, runs, asked: runs, again: false, cell: cell({ in: runs, calls: runs, est, no_est }), ...rest };
};
/** A bot known for longer than the period, whose total is that of its rows. */
const bot = (id: string, rows: UsageBotRow[], o: Partial<UsageBotPart> = {}): UsageBotPart => ({
  bot: id, name: "Atlas", rows, untied: cell({}), looks: 0, results: 0, first: FROM - D, last: FROM + 7 * D,
  total: rows.map((r) => r.cell).concat(o.untied ? [o.untied] : []).reduce((a, c) => a.map((x, i) => (x ?? 0) + (c[i] ?? 0)), cell({})), ...o,
});
const node = (name: string, bots: UsageBotPart[], o: Partial<UsageBots> = {}): BotsReply => ({ node: name, reply: { v: 1, store_id: `s-${name}`, now: WEEK.to, header: [...USAGE_HEADER], since: FROM - 9 * D, more: 0, bots, ...o } });
const one = (rows: UsageBotRow[], o: Partial<UsageBotPart> = {}, r: Partial<UsageBots> = {}, period = WEEK) => {
  const w = wasteOf([node("a", [bot("bot-1", rows, o)], r)], period), j = w.found[0] ?? w.clear[0] ?? w.little[0];
  return { ...j, signs: j.signs.map((s) => s.sign), at: w.found.length ? "found" : w.clear.length ? "clear" : "little", why: j.little.map((l) => l.why) };
};

describe("what is a sign", () => {
  it("many runs that asked the model for nothing", () => {
    const j = one([row("nothing", 96 * 7), row("confirmed", 20)]);
    expect(j).toMatchObject({ at: "found", signs: ["idle"], asked: 692, done: 20, perDay: 96, little: [] });
    expect(j.spent.est).toBe(672_000);
  });
  it("not: checks without a model, a single run, one high cache read, a bot nothing confirms, waiting, runs held by a limit, service, runs that go on", () => {
    expect(one([], { looks: 90_000 })).toMatchObject({ at: "clear", looks: 90_000 });
    expect(one([row("nothing", 1)])).toMatchObject({ at: "little", signs: [], why: ["few"] });
    expect(one([row("said", 1, { cell: cell({ cr: 90_000_000, calls: 1, est: 45_000_000 }) }), row("said", 30)])).toMatchObject({ at: "clear", done: 31 });
    expect(one([row("said", 700)])).toMatchObject({ at: "clear", done: 700 });
    expect(one([row("waits", 700)])).toMatchObject({ at: "clear", waits: 700 });
    expect(one([row("refused", 700, { asked: 0, est: 0 }), row("said", 10)])).toMatchObject({ at: "clear", asked: 10 });
    expect(one([row("nothing", 700, { why: "service" }), row("said", 10)])).toMatchObject({ at: "clear", asked: 10 });
    expect(one([row("running", 700, { again: true }), row("said", 10)])).toMatchObject({ at: "clear", asked: 10 });
  });
  it("runs that did not ask the model are in no count", () => {
    expect(one([row("nothing", 900, { asked: 9 }), row("said", 1)], {}, {}, { from: FROM, to: FROM + D })).toMatchObject({ at: "clear", asked: 10 });
  });
});

describe("the thresholds, on both sides", () => {
  const day = { from: FROM, to: FROM + D }, today = (rows: UsageBotRow[]) => one(rows, {}, { now: day.to }, day);
  it("idle: 10 runs", () => {
    expect(WASTE.idle).toEqual({ runs: 10, share: 0.5, perDay: 6 });
    expect([today([row("nothing", 9), row("said", 1)]).at, today([row("nothing", 10)]).at]).toEqual(["clear", "found"]);
  });
  it("idle: half of the runs", () => {
    expect([today([row("nothing", 20), row("said", 21)]).at, today([row("nothing", 20), row("said", 20)]).at]).toEqual(["clear", "found"]);
  });
  it("idle: 6 in 24 hours of the time that is known", () => {
    expect([one([row("nothing", 41)]).at, one([row("nothing", 42)]).at]).toEqual(["clear", "found"]);
    // The notes, or the bot, began two days before the end; the period is not over yet.
    for (const [o, r] of [[{ first: FROM + 5 * D }, {}], [{}, { since: FROM + 5 * D }], [{}, { now: FROM + 2 * D }]] as const)
      expect([one([row("nothing", 11)], o, r).at, one([row("nothing", 12)], o, r).at]).toEqual(["clear", "found"]);
    // Three hours are no day: nothing is worked up to one.
    expect(one([row("nothing", 10)], { first: FROM + 7 * D - 3 * H })).toMatchObject({ at: "found", perDay: 10, covered: { ms: 3 * H } });
  });
  it("repeats and failures: 5 runs, 30 in 100", () => {
    for (const [out, again, sign] of [["said", true, "again"], ["failed", false, "failed"]] as const) {
      const at = (n: number, rest: number) => one([row(out, n, { again }), row("said", rest)]);
      expect([at(4, 6).signs, at(5, 5).signs, at(29, 71).signs, at(30, 70).signs]).toEqual([[], [sign], [], [sign]]);
    }
  });
  it("too little: fewer than 10 runs, said beside a sign too", () => {
    expect([one([row("said", 9)]).at, one([row("said", 10)]).at]).toEqual(["little", "clear"]);
    expect(one([row("failed", 5), row("said", 3)])).toMatchObject({ at: "found", signs: ["failed"], little: [{ why: "few", runs: 8 }] });
  });
  it("too little: notes that begin within the period and cover less than a day", () => {
    const late = (ms: number) => one([row("said", 20)], {}, { since: WEEK.to - ms });
    expect([late(D - 1).why, late(D).why]).toEqual([["late"], []]);
    // The bot is new, the notes are not: all of it is known.
    expect(one([row("said", 20)], { first: WEEK.to - H }).at).toBe("clear");
  });
  it("too little: more than a fifth of the calls belong to no run whose end is known", () => {
    const untied = (n: number) => one([row("said", 80), row("unknown", 5, { why: null })], { untied: cell({ calls: n, est: 1 }) });
    expect([untied(15).why, untied(16).why]).toEqual([[], ["untied"]]);
    expect(one([row("nothing", 90)], { untied: cell({ calls: 40 }) })).toMatchObject({ at: "found", why: ["untied"] });
    // How many calls it is about is not known: that is not few.
    expect(one([row("said", 90)], { untied: cell({ calls: 0, more: 1 }) })).toMatchObject({ at: "little", why: ["untied"] });
    // From before anything was noted: all of it.
    expect(one([], { untied: cell({ calls: 40 }), first: null, last: null }, { since: null })).toMatchObject({ at: "little", why: ["few", "untied"] });
  });
});

describe("what it spent", () => {
  it("a run that repeats, finds nothing or fails is paid once, whatever speaks against it", () => {
    const j = one([row("nothing", 50, { est: 500 }), row("nothing", 40, { again: true, est: 300 }), row("failed", 60, { again: true, est: 70 }), row("said", 9, { est: 9000 })]);
    expect(j.signs).toEqual(["idle", "again", "failed"]);
    expect(j.spent.est).toBe(870);
    // Only what is behind the signs that are there.
    expect(one([row("nothing", 90, { est: 500 }), row("failed", 4, { est: 70 })]).spent.est).toBe(500);
  });
  it("the largest first; a part of the price counts for what is known, none at all is last", () => {
    const idle = (id: string, est: number | null, no_est = 0) => bot(id, [row("nothing", 90, { est, no_est })]);
    const w = wasteOf([node("a", [idle("none", null, 90), idle("part", 500, 9), idle("zero", 0), idle("small", 400)]), node("b", [idle("large", 600)])], WEEK);
    expect(w.found.map((j) => [j.bot, j.spent.est, j.spent.gaps.usd])).toEqual([["large", 600, false], ["part", 500, true], ["small", 400, false], ["zero", 0, false], ["none", null, true]]);
  });
  it("another period is judged by itself", () => {
    const rows = [row("nothing", 14)];
    expect([one(rows, {}, {}, { from: WEEK.to - D, to: WEEK.to }).at, one(rows).at]).toEqual(["found", "clear"]);
  });
});

describe("nodes", () => {
  it("one is missing, one is too old, one has not answered: nothing is said of them, and what the others say stands", () => {
    const old = { node: "c", error: "unknown variant `deck.usage.bots`" }, gone = { node: "b", error: "offline" };
    const w = wasteOf([node("a", [bot("bot-1", [row("nothing", 90)])]), gone, old, { node: "d" }], WEEK);
    expect([w.found.length, w.clear.length, w.failed, w.waiting]).toEqual([1, 0, [gone, old], ["d"]]);
    expect(wasteOf([old], WEEK)).toEqual({ found: [], clear: [], little: [], waiting: [], failed: [old], more: 0, late: [] });
  });
  it("equal names, on two nodes and on one, are told apart; one without a name by its id", () => {
    const idle = [row("nothing", 90)];
    const w = wasteOf([node("a", [bot("bot-0000000a1b2c3", idle), bot("bot-0000000d4e5f6", idle), bot("bot-0000000778899", idle, { name: null })]), node("b", [bot("bot-0000000aabbcc", idle)])], WEEK);
    const names = wasteNames(w.found);
    expect(w.found.map((j) => [j.node, names.get(j.id)])).toEqual([["a", "CONSTRUCT · 778899"], ["a", "Atlas · a1b2c3"], ["a", "Atlas · d4e5f6"], ["b", "Atlas"]]);
    // The same bot on two nodes: each is judged by what it did there.
    const moved = wasteOf([node("a", [bot("bot-1", idle)]), node("b", [bot("bot-1", [row("said", 90)])])], WEEK);
    expect([moved.found.map((j) => j.node), moved.clear.map((j) => j.node)]).toEqual([["a"], ["b"]]);
  });
  it("a node that tells of no bot, but has not noted for all of the period, does not say that none ran", () => {
    const late = (since: number | null, o: Partial<UsageBots> = {}) => wasteOf([node("a", [], { since, ...o })], WEEK).late;
    expect([late(FROM), late(FROM + 1), late(null), late(null, { more: 1 })]).toEqual([[], [{ node: "a", since: FROM + 1 }], [{ node: "a", since: null }], []]);
  });
  it("bots that did not fit into a reply are counted", () => expect(wasteOf([node("a", [], { more: 3 }), node("b", [], { more: 1 })], WEEK).more).toBe(4));
});

describe("beside the details of #219", () => {
  const details = (b: UsageBot) => { const s = botSum([{ node: "a", reply: b }], WEEK.from); return { total: s.total, idle: s.lines.filter((l) => l.out === "nothing" && l.why !== "service").reduce((a, l) => a + (l.sum.est ?? 0), 0) }; };
  it("the server's sample: 40 of its 53 finished runs found nothing, for what the details say", () => {
    const all = sample["deck.usage.bots"] as unknown as UsageBots, own = sample["deck.usage.bot"] as unknown as UsageBot;
    expect(all.header).toEqual([...USAGE_HEADER]);
    for (const k of ["bot", "name", "total", "untied", "rows", "looks", "results"] as const) expect(all.bots[0][k]).toEqual(own[k]);
    const w = wasteOf([{ node: "a", reply: all }], { from: all.now - 2 * D, to: all.now });
    expect(w.found.map((j) => [j.bot, j.signs, j.asked, j.spent.est])).toEqual([["bot-0a1b2c3d", [{ sign: "idle", runs: 40 }], 53, details(own).idle]]);
    expect(w.clear.map((j) => j.bot)).toEqual(["bot-4e5f6a7b"]);
  });
  it("the stand-in: the same totals and the same spend", async () => {
    globalThis.window ??= {} as never;
    const ask = telemetryScene("nodes,bots,waste"), server = "deck-server/try";
    const all = await ask(server, "bots", WEEK) as UsageBots, w = wasteOf([{ node: "a", reply: all }], WEEK);
    expect(w.found.length).toBeGreaterThan(1);
    for (const j of w.found) {
      const d = details(await ask(server, "bot", { ...WEEK, bot: j.bot }) as UsageBot);
      expect([valueOf(j.total, "tokens"), j.total.est]).toEqual([valueOf(d.total, "tokens"), d.total.est]);
      if (j.signs.every((s) => s.sign === "idle")) expect(j.spent.est ?? 0).toBe(d.idle);
    }
  });
});
