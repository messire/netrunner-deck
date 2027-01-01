/**
 * The browser stand-in's usage (src/tauri.ts): `deck.usage.*` on made-up
 * figures, by the contract of src/usage-rpc.ts. Seven days are the demo week of
 * #153 (24.80M on four nodes); any other period repeats its days.
 *
 * `?telemetry=` with one or more of, joined by commas: `nodes` (the four nodes
 * in place of the stand-in's servers), `partial` (one node lacks calls, one
 * began in mid-week), `late` (every node began in mid-week, and on one day nothing was asked), `offline`, `old` (a deck-server without it), `fail`
 * (every node), `empty`, `slow` (the first answer after 3 s, the others one by one), `never`, `many` (groups
 * with long names), `huge` (figures of many digits), `bots` (bots with equal, long and missing names, one renamed on one node), with it one of `waste` (some ask the model for nothing),
 * `few` (hardly any runs), `clear` (nothing to see in any), `oldbots` (no node knows `deck.usage.bots`), `folded` (the bots are among a node's `other`). Test hook: `window.__deckUsage` (what was asked).
 */
import { USAGE_HEADER, type UsageAttribution, type UsageBot, type UsageBotAsk, type UsageBotRow, type UsageBots, type UsageBotsAsk, type UsageCall, type UsageCell, type UsageCoverage, type UsageDetailAsk, type UsageGroup, type UsageReport, type UsageShare, type UsageSlice, type UsageSliceName, type UsageWhere } from "./usage-rpc";

const K = 1000;
/** in, out, cr, cw of the demo week, and its share of the calls in percent. */
const NODES = [
  { id: "deck-server/try", name: "node-a", week: [3200, 1200, 7000, 1000], part: 50 },
  { id: "demo/b", name: "node-b", week: [1600, 600, 3500, 500], part: 25 },
  { id: "demo/c", name: "node-c", week: [1000, 420, 2000, 300], part: 15 },
  { id: "demo/d", name: "node-d", week: [600, 280, 1400, 200], part: 10 },
];
const DAYS = [2600, 4200, 1800, 3200, 5600, 4000, 3400];
const CALLS = [596, 963, 413, 734, 1284, 917, 780];
const at = (name: (typeof USAGE_HEADER)[number]) => USAGE_HEADER.indexOf(name);

/** `n` in whole parts after `weights`, nothing lost. */
function parts(n: number, weights: readonly number[]): number[] {
  const all = weights.reduce((a, b) => a + b, 0) || 1;
  let sum = 0, given = 0;
  return weights.map((w) => { sum += w; const upTo = Math.floor((n * sum) / all + 1e-9); const one = upTo - given; given = upTo; return one; });
}
const split = (cell: UsageCell, weights: readonly number[]): UsageCell[] => {
  const by = cell.map((n) => (n === null ? null : parts(n, weights)));
  return weights.map((_, i) => by.map((p) => (p ? p[i] : null)));
};
const add = (a: UsageCell, b: UsageCell): UsageCell => a.map((x, i) => (x === null ? b[i] : b[i] === null ? x : x + b[i]!));
const zero = (): UsageCell => USAGE_HEADER.map((h) => (h === "paid" ? null : 0));

const LONG = "a-provider-with-a-very-long-name/and-a-model-of-the-same-kind-that-goes-on-and-on-preview-2026-12";
type Named = [key: string, weight: number, name?: string];
const GROUPS: Record<Exclude<UsageSliceName, "nodes">, Named[]> = {
  identities: [["11111111-0000-4000-8000-000000000001", 70, "demo-one"], ["11111111-0000-4000-8000-000000000002", 27, "demo-two"], ["unknown", 3]],
  providers: [["claude", 92], ["codex", 8]],
  models: [["claude-opus-5", 55], ["claude-sonnet-5", 30], ["claude-haiku-5-5", 7], ["gpt-6-codex", 8]],
  consumers: [["main", 30], ["worker", 48], ["session", 10], ["construct/news", 7], ["component/slack", 3], ["unknown", 2]],
  sources: [["desktop", 60], ["slack", 18], ["schedule", 12], ["internal", 6], ["api", 4]],
  stages: [["execution", 58], ["coordination", 14], ["review", 9], ["recheck", 4], ["monitoring", 5], ["messages", 3], ["styling", 1], ["service", 3], ["unknown", 3]],
  marks: [["retry", 2], ["resume", 3], ["compact", 1], ["switch", 1]],
};

/** The bots of `bots`: which nodes have it, and what they call it. */
const BOTS: { id: string; weight: number; names: Record<number, string | null> }[] = [
  { id: "bot-0000000a1b2c3", weight: 40, names: { 0: "Atlas" } },
  { id: "bot-0000000d4e5f6", weight: 34, names: { 1: "Atlas" } },
  { id: "bot-0000000778899", weight: 28, names: { 0: "Beacon", 1: "Beacon West" } },
  { id: "bot-0000000aabbcc", weight: 22, names: { 0: "Collects the open questions of the acme workspace every morning and sorts them by who can answer them" } },
  { id: "bot-0000000ddeeff", weight: 16, names: { 0: null, 3: null } },
];
/** Tasks of any bot, by their own keys. */
const GIGS: Named[] = [["", 40], ["question/1767000000.000100", 25, "Answer in the acme channel"], ["question/1767000000.000200", 18, "Answer in the acme channel"], ["weekly", 10]];
/** Its runs: cause, again, outcome, runs, those that asked the model, weight of their spend. */
const RUNS: [UsageBotRow["why"], boolean, UsageBotRow["out"], number, number, number][] = [
  ["event", false, "confirmed", 9, 9, 46], ["time", false, "nothing", 14, 14, 21], ["event", true, "confirmed", 1, 1, 8], ["event", false, "failed", 1, 1, 7], ["answer", false, "waits", 1, 1, 4], ["time", false, "said", 2, 2, 8], ["service", false, "stopped", 1, 0, 0],
];

/** The same of `waste`, by the place in BOTS: idle rounds, failures and repeats, idle ones without a price, idle and repeats at once. */
const WASTED: (typeof RUNS)[] = [
  [["time", false, "nothing", 290, 290, 62], ["event", false, "confirmed", 34, 34, 28], ["answer", false, "waits", 2, 2, 4]],
  [["event", false, "failed", 9, 9, 24], ["event", true, "failed", 8, 8, 21], ["event", true, "said", 4, 4, 12], ["event", false, "said", 11, 11, 30]],
  [["time", false, "nothing", 168, 168, 70], ["time", false, "said", 20, 20, 25]],
  [["event", false, "confirmed", 6, 6, 40], ["time", false, "nothing", 1, 1, 8]],
  [["time", false, "nothing", 60, 60, 30], ["time", true, "nothing", 45, 45, 22], ["event", false, "confirmed", 30, 30, 34]],
];
const FEW: typeof RUNS = [["event", false, "confirmed", 2, 2, 46], ["time", false, "nothing", 1, 1, 21]];

export const telemetryNodes = () => NODES.map((n) => ({ id: n.id, name: n.name }));

export function telemetryScene(kinds: string) {
  const is = new Set(kinds.split(","));
  const groups = (slice: Exclude<UsageSliceName, "nodes">, node = 0): Named[] => {
    if (is.has("many") && slice === "models") return Array.from({ length: 29 }, (_, i): Named => [`${LONG}-${i + 1}`, 60 - i]);
    if (is.has("bots") && slice === "consumers") return [...GROUPS.consumers, ...BOTS.flatMap((b): Named[] => (node in b.names ? [[`construct/${b.id}`, b.weight, b.names[node] ?? undefined]] : []))];
    return GROUPS[slice];
  };
  const nodeOf = (server: string) => Math.max(0, NODES.findIndex((n) => n.id === server));

  /** The spend of a node in one column. */
  const column = (node: number, i: number): UsageCell => {
    const n = NODES[node], d = i % 7;
    if (is.has("empty") || (is.has("late") && d === 4)) return zero();
    const total = (DAYS[d] * n.part) / 100 * K;
    const [input, out, , cw] = n.week.map((w) => parts(w * K, DAYS)[d]);
    const calls = parts(CALLS[d], NODES.map((x) => x.part))[node];
    const cell = zero();
    cell[at("in")] = input; cell[at("out")] = out; cell[at("cw")] = cw; cell[at("cr")] = total - input - out - cw;
    cell[at("calls")] = calls; cell[at("ms")] = calls * 11_400;
    cell[at("est")] = Math.round(input * 5 + out * 25 + cw * 6.25 + cell[at("cr")]! * 0.5);
    cell[at("no_paid")] = calls;
    if (node === 3) { cell[at("paid")] = 180_000; cell[at("no_paid")] = calls - 10; }
    if (is.has("partial") && node === 1) { cell[at("no_cw")] = 3; cell[at("no_est")] = 3; cell[at("more")] = 1; cell[at("no_ms")] = 2; cell[at("rest")] = Math.round(input / 40); }
    return is.has("huge") ? cell.map((n) => n && n * 100_003) : cell;
  };
  const from = (node: number, edges: number[]) => (is.has("late") || (is.has("partial") && node === 2) ? edges[2] + 9 * 3600 * K : null);
  const columns = (node: number, edges: number[]) => edges.slice(0, -1).map((_, i) => { const f = from(node, edges); return f !== null && f >= edges[i + 1] ? zero() : column(node, i); });

  /** A node that cannot tell whose all of it was: most of the reasons, a little of each. */
  const attribution = (total: UsageCell): UsageAttribution => {
    const calls = total[at("calls")] ?? 0, spent = total.slice(0, 4).reduce<number>((a, n) => a + (n ?? 0), 0), rest = total[at("rest")] ?? 0;
    const part = (n: number): UsageShare => ({ calls: Math.floor(calls * n), tokens: Math.floor(spent * n) });
    const but = (...lost: UsageShare[]): UsageShare => ({ calls: calls - lost.reduce((a, l) => a + l.calls, 0), tokens: spent - lost.reduce((a, l) => a + l.tokens, 0) });
    const unknown = { before: part(0.1), unseen: part(0), message: part(0.04), chain: part(0.01), agent: part(0.02), service: part(0.03), rest: { calls: 0, tokens: rest } };
    const { before, message, agent, service } = unknown;
    return { consumer: but(before), task: but(before, message, service, unknown.rest), stage: but(before, agent, unknown.rest), unknown };
  };

  const report = (node: number, edges: number[]): UsageReport => {
    const buckets = columns(node, edges), total = buckets.reduce(add, zero());
    const slice = (name: Exclude<UsageSliceName, "nodes">): UsageSlice => {
      const g = groups(name, node), more = is.has("many") && name === "models" ? 12 : 0;
      const cells = split(total, [...g.map(([, w]) => w), ...(more ? [20] : name === "marks" ? [93] : [])]);
      const bots = is.has("folded") && name === "consumers" ? cells.filter((_, i) => g[i]?.[0].startsWith("construct/bot-")) : [];
      if (bots.length) return { rows: g.flatMap(([key, , label], i) => (key.startsWith("construct/bot-") ? [] : [{ key, name: label ?? null, cell: cells[i] }])), other: { groups: bots.length, cell: bots.reduce(add, zero()) } };
      return { rows: is.has("empty") ? [] : g.map(([key, , label], i): UsageGroup => ({ key, name: label ?? null, cell: cells[i] })), other: more ? { groups: more, cell: cells[g.length] } : null };
    };
    const stages = slice("stages");
    const coverage: UsageCoverage = {
      from: from(node, edges) ?? edges[0] - 90 * 86_400 * K, importing: false, behind: 0, foreign: 0, unlisted: { compact: 0, requests: 0 },
      rest: null, history_gap: is.has("partial") && node === 1 ? USAGE_HEADER.map((h) => (h === "in" ? 410_000 : h === "out" ? 90_000 : 0)) : null, unsettled: null, no_total: is.has("partial") && node === 1 ? 2 : 0, undecided: is.has("partial") && node === 0 ? 1 : 0, incomplete: is.has("partial") && node === 1 ? 3 : 0, bad_lines: 0,
      attribution: is.has("partial") && node === 1 ? attribution(total) : undefined,
    };
    return {
      v: 1, store_id: `store-${node}`, now: Date.now(), header: [...USAGE_HEADER], coverage, total,
      overhead: { known: stages.rows.filter((r) => r.key !== "execution" && r.key !== "unknown").reduce((a, r) => add(a, r.cell), zero()), unknown: stages.rows.find((r) => r.key === "unknown")?.cell ?? zero() },
      buckets,
      groups: {
        nodes: { rows: [{ key: `store-${node}`, name: null, cell: total }], other: null },
        identities: slice("identities"), providers: slice("providers"), models: slice("models"), consumers: slice("consumers"), sources: slice("sources"), stages, marks: slice("marks"),
      },
    };
  };

  // ---- the detail: each level a part of the one above it ----------------------------------------
  const TASKS = Array.from({ length: 130 }, (_, i): Named => [`task-${i + 1}`, 140 - i, i % 9 === 0 ? `Task ${i + 1}: a title that is long enough to be cut in a narrow window` : `Task ${i + 1}`]);
  const LEVEL: Record<UsageDetailAsk["by"], Named[]> = {
    task: TASKS, session: [["s-1", 5, "Main work"], ["s-2", 3, "Fixes"], ["unknown", 1]], agent: [["main", 7], ["code-reviewer", 2]], stage: GROUPS.stages.slice(0, 4), mark: GROUPS.marks,
  };
  const level = (by: UsageDetailAsk["by"], where: UsageWhere): Named[] => {
    const bot = where.consumer?.startsWith("construct/bot-") ? where.consumer.slice(10) : null;
    return by === "task" && bot ? GIGS.map(([key, weight, title]) => [`bot/${bot}${key && `/${key}`}`, weight, title]) : LEVEL[by];
  };
  const SLICE_OF: [keyof UsageWhere, Exclude<UsageSliceName, "nodes">][] = [["identity", "identities"], ["provider", "providers"], ["model", "models"], ["consumer", "consumers"], ["source", "sources"]];
  const cellOf = (node: number, edges: number[], where: UsageWhere): UsageCell => {
    let cell = report(node, edges).total;
    const narrow = (names: Named[], key: string | undefined) => { if (key !== undefined) cell = split(cell, names.map(([, w]) => w))[names.findIndex(([k]) => k === key)] ?? zero(); };
    for (const [k, slice] of SLICE_OF) narrow(groups(slice, node), where[k]);
    for (const by of ["task", "session", "agent", "stage"] as const) narrow(level(by, where), where[by]);
    return cell;
  };
  const daily = (a: { from: number; to: number }) => { const n = Math.max(1, Math.round((a.to - a.from) / 86_400_000)); return Array.from({ length: n + 1 }, (_, i) => (i === n ? a.to : a.from + i * 86_400_000)); };

  /** Three bots differ from the rest: one has nothing confirmed, of one a program looks for what it reported, of one the notes begin in mid-period; the nameless one's second node is too old. */
  const bot = (node: number, ask: UsageBotAsk): UsageBot => {
    const which = BOTS.findIndex((b) => b.id === ask.bot);
    if (which === 4 && node === 3 && !is.has("clear") && !is.has("few")) throw new Error("invalid request: unknown variant `deck.usage.bot`");
    const total = cellOf(node, daily(ask), { consumer: `construct/${ask.bot}` }), late = which === 3 && !is.has("clear") && !is.has("few");
    if (is.has("partial")) total[at("no_est")] = 2;
    if (is.has("waste") && which === 2) { total[at("est")] = null; total[at("no_est")] = total[at("calls")]; }
    if (is.has("waste") && which === 1) total[at("no_est")] = 6;
    const runs = is.has("few") ? FEW : is.has("waste") && WASTED[which] ? WASTED[which] : which === 1 ? RUNS.filter(([, , out]) => out !== "confirmed") : RUNS;
    const cells = split(total, [...runs.map((r) => r[5]), late ? 60 : 4]);
    return {
      v: 1, store_id: `store-${node}`, now: Date.now(), header: [...USAGE_HEADER], bot: ask.bot, name: BOTS[which]?.names[node] ?? null, total, untied: cells[runs.length],
      rows: runs.map(([why, again, out, n, asked], i) => ({ why, again, out, runs: n, asked, cell: cells[i] })), looks: 610, since: late ? ask.from + 3 * 86_400_000 + 9 * 3600_000 : ask.from - 9 * 86_400_000, results: which === 1 ? 0 : 10,
      ...(which === 2 && node === 0 && { proofs: { there: 4, waiting: 1, missing: 1 } }), ...(which === 2 && node === 1 && { proofs: { there: 2, source: 1 } }),
    };
  };

  const bots = (node: number, ask: UsageBotsAsk): UsageBots => {
    // (As the last node does with `bot`.)
    if (is.has("oldbots") || (is.has("bots") && node === 3 && !is.has("clear") && !is.has("few"))) throw new Error("invalid request: unknown variant `deck.usage.bots`");
    const ids = groups("consumers", node).flatMap(([key]) => (key.startsWith("construct/bot-") ? [key.slice(10)] : []));
    const all = ids.map((id) => bot(node, { ...ask, bot: id }));
    return {
      v: 1, store_id: `store-${node}`, now: Date.now(), header: [...USAGE_HEADER], since: ask.from - 9 * 86_400_000, more: 0,
      bots: all.map(({ bot, name, total, untied, rows, looks, results }) => ({ bot, name, total, untied, rows, looks, results, first: ask.from - 8 * 86_400_000, last: Math.min(ask.to, Date.now()) - 600_000 })),
    };
  };

  return async (server: string, method: string, params: Record<string, unknown>): Promise<unknown> => {
    ((window as unknown as { __deckUsage?: unknown[] }).__deckUsage ??= []).push({ server, method, params });
    const node = nodeOf(server);
    if (is.has("never")) return new Promise(() => {});
    await new Promise((r) => setTimeout(r, is.has("slow") ? 3000 + node * 700 : 20 + node * 15));
    if (is.has("fail")) throw new Error("the server closed the connection");
    if (is.has("old") && node === 3) throw new Error("invalid request: unknown variant `deck.usage.report`");
    if (method === "report") return report(node, params.edges as number[]);
    if (method === "bots") return bots(node, params as unknown as UsageBotsAsk);
    if (method === "bot") return bot(node, params as unknown as UsageBotAsk);
    const ask = params as unknown as UsageDetailAsk;
    const cell = cellOf(node, daily(ask), ask.where ?? {});
    const start = Number(ask.cursor ?? 0), limit = ask.limit ?? 50, head = { v: 1, store_id: `store-${node}`, now: Date.now() };
    const next = (n: number) => (start + limit < n ? String(start + limit) : null);
    if (method === "detail") {
      const names = level(ask.by, ask.where ?? {}), cells = split(cell, names.map(([, w]) => w));
      const rows = names.map(([key, , title], i) => ({ key, title: title ?? null, project: ask.by === "session" && key !== "unknown" ? "demo-project" : null, first: ask.from, last: ask.to - 1, cell: cells[i] }));
      return { ...head, header: [...USAGE_HEADER], by: ask.by, sort: ask.sort ?? "tokens", rows: rows.slice(start, start + limit), next: next(rows.length) };
    }
    const n = Math.max(1, cell[at("calls")] ?? 1), each = split(cell, Array(n).fill(1));
    const last = (i: number) => i === n - 1 && !!cell[at("rest")];
    const rows = each.map((c, i): UsageCall => ({
      id: `msg_${n - i}`, rest: last(i), at: ask.to - 3600_000 - i * 95_000, provider: "claude", model: "claude-opus-5", plan: "subscription", identity: null, session: "s-1", agent: null, task: "task-1",
      consumer: "worker", source: "desktop", stage: "execution", mark: i === 2 ? "retry" : i === 5 ? "resume" : null, in: c[0], out: c[1], cr: c[2], cw: c[3], ms: last(i) ? null : c[at("ms")], est: c[at("est")], paid: null, inc: [],
    }));
    return { ...head, rows: rows.slice(start, start + limit), next: next(n) };
  };
}
