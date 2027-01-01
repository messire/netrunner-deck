/**
 * The usage report on Deck's side (#153): bounds of the columns, several nodes'
 * replies put together, what is missing, shares and units. Pure; asking the
 * nodes is telemetryLoad.ts, the screen components/TelemetryView.tsx.
 */

import { wording } from "./lexicon/copy";
import { USAGE_WHY, type UsageCall, type UsageCell, type UsageCoverage, type UsageReport, type UsageRow, type UsageShare, type UsageSort, type UsageWhere, type UsageWhy } from "./usage-rpc";

export const METRICS = ["tokens", "usd", "calls", "time"] as const;
export type Metric = (typeof METRICS)[number];
export const SLICES = ["nodes", "identities", "providers", "models", "consumers", "sources"] as const;
export type Slice = (typeof SLICES)[number];
/** As they are listed; overhead is all but the work itself and what nobody knows. */
const STAGES: readonly string[] = ["execution", "coordination", "review", "recheck", "monitoring", "messages", "styling", "service", "unknown"];
/** Money comes in millionths. */
const MICRO = 1_000_000;

/** What one node contributed: its report, or why there is none (`waiting` without either). */
export interface NodeReply { id: string; name: string; report?: UsageReport; error?: string }

// ---- sums ---------------------------------------------------------------------------------------

const FIGURES = ["in", "out", "cr", "cw", "calls", "ms", "est", "paid", "rest", "rest_ms", "rest_est"] as const;
type Figure = (typeof FIGURES)[number];
export type Gaps = Record<Metric, boolean>;
export type Sum = Record<Figure, number | null> & { gaps: Gaps };

export const emptySum = (): Sum => ({ in: null, out: null, cr: null, cw: null, calls: null, ms: null, est: null, paid: null, rest: null, rest_ms: null, rest_est: null, gaps: { tokens: false, usd: false, calls: false, time: false } });
const plus = (a: number | null, b: number | null | undefined) => (b == null ? a : (a ?? 0) + b);
/** The counts of a cell that say a figure is too low. */
const GAP_COLS: Record<Metric, readonly string[]> = { tokens: ["no_in", "no_out", "no_cr", "no_cw"], usd: ["no_est"], calls: ["more"], time: ["no_ms"] };

/**
 * Adds a cell to `sum`: an unknown figure stays unknown beside known ones. The
 * part no call accounts for has calls nobody counted, and a time and a price
 * only where the process told them.
 */
export function addCell(sum: Sum, header: readonly string[], cell: UsageCell): Sum {
  const at = (name: string) => cell[header.indexOf(name)];
  for (const f of FIGURES) sum[f] = plus(sum[f], at(f));
  for (const m of METRICS) if (GAP_COLS[m].some((c) => (at(c) ?? 0) > 0)) sum.gaps[m] = true;
  if (at("rest")) {
    sum.gaps.calls = true;
    if (!at("rest_ms")) sum.gaps.time = true;
    if (!at("rest_est")) sum.gaps.usd = true;
  }
  return sum;
}
export const sumOf = (header: readonly string[], cell: UsageCell) => addCell(emptySum(), header, cell);

/** A sum's figure in a metric; null when nobody knows it. USD is the estimate: what was charged is a column of its own. */
export function valueOf(s: Sum, m: Metric): number | null {
  if (m === "usd") return s.est;
  if (m === "calls") return s.calls;
  if (m === "time") return s.ms;
  return [s.in, s.out, s.cr, s.cw].reduce<number | null>((a, b) => plus(a, b), null);
}
/** Without what no call accounts for: that part has no calls to be divided by. */
export function tokensPerCall(s: Sum): number | null {
  const t = valueOf(s, "tokens");
  return t === null || !s.calls ? null : Math.max(0, t - (s.rest ?? 0)) / s.calls;
}
export const averageMs = (s: Sum) => (s.ms === null || !s.calls ? null : Math.max(0, s.ms - (s.rest_ms ?? 0)) / s.calls);

/** How much of it no call accounts for, in the metric where it is known, else in tokens; null: nothing. */
export const restText = (s: Sum, m: Metric): string | null =>
  !s.rest ? null : m === "usd" && s.rest_est ? usd(s.rest_est) : m === "time" && s.rest_ms ? duration(s.rest_ms) : tokens(s.rest);

// ---- what is missing ------------------------------------------------------------------------------

/**
 * The fields of a node's coverage that are a gap, per metric. Compactions and
 * requests without an answer are nearly always there: they are a gap of CALLS
 * and TIME only. For TOKENS and USD they are in the process's total, unless it
 * said none (`no_total`). No gap: `foreign` (another node counts those calls),
 * `rest` and `incomplete` (each cell says what it lacks), `undecided` (most
 * likely not Deck's, and there for ever: named, see `notesOf`).
 */
const ANY = ["importing", "behind", "bad_lines"] as const;
export const GAP_FIELDS: Record<Metric, readonly (keyof UsageCoverage)[]> = {
  tokens: [...ANY, "no_total", "history_gap", "unsettled"],
  usd: [...ANY, "no_total", "history_gap", "unsettled"],
  calls: [...ANY, "unlisted"],
  time: [...ANY, "unlisted"],
};
/** Where a node's data begin; one that has nothing yet: never. */
const begin = (c: UsageCoverage) => c.from ?? Infinity;
/** Whether a node's figures for the period from `from` on may be too low. */
export function gapOf(c: UsageCoverage, m: Metric, from: number): boolean {
  return begin(c) > from || GAP_FIELDS[m].some((f) => {
    const v = c[f];
    // Cells and counts: a gap when anything in them is.
    if (v && typeof v === "object") return Object.values(v).some((n) => (n ?? 0) > 0);
    return !!v;
  });
}

const THREE = ["consumer", "task", "stage"] as const;
/** Of the nodes that say so: all of it, what of it has each of the three, and why the other part lacks one. */
export interface Whose { all: UsageShare; known: Record<(typeof THREE)[number], UsageShare>; why: Record<UsageWhy, UsageShare> }
const none = (): UsageShare => ({ calls: 0, tokens: 0 });
const join = (a: UsageShare, b: UsageShare | undefined) => { a.calls += b?.calls ?? 0; a.tokens += b?.tokens ?? 0; };
function addWhose(to: Whose | null, r: UsageReport): Whose | null {
  const said = r.coverage.attribution;
  if (!said) return to;
  const out = to ?? { all: none(), known: { consumer: none(), task: none(), stage: none() }, why: { before: none(), unseen: none(), message: none(), chain: none(), agent: none(), service: none(), rest: none() } };
  const total = sumOf(r.header, r.total);
  join(out.all, { calls: total.calls ?? 0, tokens: valueOf(total, "tokens") ?? 0 });
  for (const k of THREE) join(out.known[k], said[k]);
  for (const k of USAGE_WHY) join(out.why[k], said.unknown[k]);
  return out;
}
/** How much is known of whose it is, and of the other part why not; nothing where all is known. */
function whoseText({ all, known, why }: Whose): string[] {
  const w = wording.telemetry.cover;
  const lost = USAGE_WHY.filter((k) => why[k].calls || why[k].tokens);
  if (!lost.length) return [];
  // Rounded down: 100% is all of it.
  const pc = (part: number, of: number) => (!of ? UNKNOWN : part && part / of < 0.01 ? "<1%" : `${Math.floor((part / of) * 100 + 1e-9)}%`);
  const [consumer, task, stage] = THREE.map((k) => `${pc(known[k].calls, all.calls)} / ${pc(known[k].tokens, all.tokens)}`);
  return [w.attributed(consumer, task, stage), w.unknown(lost.map((k) => `${w.amount(why[k].calls, tokens(why[k].tokens))} ${w.why[k]}`).join(", "))];
}

/** What the nodes say they lack, put together; the two sums stand beside the total. */
export interface Notes { importing: string[]; behind: number; no_total: number; undecided: number; bad_lines: number; unlisted: number; history_gap: Sum | null; unsettled: Sum | null; whose: Whose | null }
export function notesOf(replies: readonly NodeReply[]): Notes {
  const out: Notes = { importing: [], behind: 0, no_total: 0, undecided: 0, bad_lines: 0, unlisted: 0, history_gap: null, unsettled: null, whose: null };
  for (const { name, report } of onceEach(replies)) {
    if (!report) continue;
    const c = report.coverage;
    if (c.importing) out.importing.push(name);
    for (const f of ["behind", "no_total", "undecided", "bad_lines"] as const) out[f] += c[f];
    out.whose = addWhose(out.whose, report);
    out.unlisted += c.unlisted.compact + c.unlisted.requests;
    for (const f of ["history_gap", "unsettled"] as const) { const cell = c[f]; if (cell?.some((n) => !!n)) out[f] = addCell(out[f] ?? emptySum(), report.header, cell); }
  }
  return out;
}
/** Those as words, for one metric. An amount nobody knows in it is said in tokens. */
export function notesText(n: Notes, m: Metric): string[] {
  const w = wording.telemetry.cover;
  const amount = (s: Sum) => (m !== "calls" && valueOf(s, m) ? figure(m, valueOf(s, m)) : `${tokens(valueOf(s, "tokens"))} ${wording.telemetry.metrics.tokens}`);
  return [
    n.importing.length ? w.importing(n.importing.join(", ")) : null,
    n.behind ? w.behind(n.behind) : null,
    n.bad_lines ? w.badLines(n.bad_lines) : null,
    n.no_total ? w.noTotal(n.no_total) : null,
    // They make CALLS and TIME too low, not the others.
    n.unlisted && (m === "calls" || m === "time") ? w.unlisted(n.unlisted) : null,
    n.undecided ? w.undecided(n.undecided) : null,
    n.history_gap ? w.historyGap(amount(n.history_gap)) : null,
    n.unsettled ? w.unsettled(amount(n.unsettled)) : null,
    ...(n.whose ? whoseText(n.whose) : []),
  ].filter((x): x is string => x !== null);
}

// ---- names ------------------------------------------------------------------------------------------

/**
 * What the replies call the groups of a slice, by store and key. Of two servers
 * over one store the second may know a name the first does not; a name never
 * goes from one store to another.
 */
function namesIn(all: readonly NodeReply[], slice: Slice): (store: string, key: string) => string | null {
  const said = new Map<string, Map<string, string>>();
  if (slice !== "nodes") for (const { report } of all) {
    if (!report) continue;
    const of = said.get(report.store_id) ?? new Map<string, string>();
    for (const g of report.groups[slice].rows) if (g.name !== null && !of.has(g.key)) of.set(g.key, g.name);
    said.set(report.store_id, of);
  }
  return (store, key) => said.get(store)?.get(key) ?? null;
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-/i, SHORT = 12;
/** What of an id is enough to tell two apart: the end of a bot's (`bot-…`), the beginning of others. */
export const shortId = (id: string) => (id.length <= SHORT ? id : id.startsWith("bot-") ? id.slice(-6) : id.slice(0, UUID.test(id) ? 8 : SHORT));

/** A row's text, and its whole id when the text is not it. */
export interface Label { text: string; id: string | null }
interface Thing {
  id: string;
  key: string;
  /** What of the key tells it apart, where `shortId` would not. */
  short?: string;
  nodes: readonly string[];
  /** Said before the name, and before a short id where there is none: a role or a kind. */
  before: string | null;
  kind: string;
  names: readonly (readonly [node: string, name: string])[];
  /** Said after it. */
  after?: string | null;
}
/** A word of Deck's own or a name that is its own id: nothing to look up, nothing to tell apart. */
interface Word { id: string; word: string }

/** The one rule for all of them. Same texts of different things get their node, then a short id, then the whole one. */
function labelled(things: readonly (Thing | Word)[], nodeName: (id: string) => string): Map<string, Label> {
  const short = (t: Thing) => t.short ?? shortId(t.key);
  const rows = things.map((t) => {
    if ("word" in t) return { id: t.id, thing: null, text: t.word };
    const all = [...new Set(t.names.map(([, n]) => n))];
    const name = all.length > 1 ? t.names.map(([node, n]) => `${n} (${nodeName(node)})`).join(" / ") : all[0];
    return { id: t.id, thing: t, text: [name === undefined ? t.before ?? t.kind : t.before, name ?? short(t), t.after].filter(Boolean).join(" · ") };
  });
  const where = (t: Thing) => t.nodes.map(nodeName).join(", ");
  for (const more of [where, short, (t: Thing) => t.key]) {
    const same = new Map<string, typeof rows>();
    for (const r of rows) same.set(r.text, [...(same.get(r.text) ?? []), r]);
    // What all of them share tells nothing.
    for (const [text, group] of same) if (group.length > 1 && new Set(group.map((r) => r.thing && more(r.thing))).size > 1)
      for (const r of group) if (r.thing && !text.endsWith(` · ${more(r.thing)}`)) r.text = `${text} · ${more(r.thing)}`;
  }
  return new Map(rows.map((r) => [r.id, { text: r.text, id: r.thing && r.thing.key !== r.text ? r.thing.key : null }]));
}
/** The nodes by id, two of one name told apart. */
export function nodeNames(all: readonly NodeReply[]): (id: string) => string {
  const by = labelled(all.map((r) => ({ id: r.id, key: r.id, nodes: [], before: null, kind: wording.telemetry.group.nodes, names: [[r.id, r.name]] })), (id) => id);
  return (id) => by.get(id)?.text ?? id;
}

const CONSTRUCT = "construct/";
/** The bot a group of CONSUMERS is. */
export const botOf = (slice: Slice, key: string): string | null => (slice === "consumers" && key.startsWith(CONSTRUCT) ? key.slice(CONSTRUCT.length) : null);

/** The groups of a slice as they are called, by row. */
export function rowLabels(rows: readonly Row[], slice: Slice, all: readonly NodeReply[]): Map<string, Label> {
  const w = wording.telemetry, nodeName = nodeNames(all);
  return labelled(rows.map((r): Thing | Word => {
    const { id, key, nodes, names } = r;
    if (r.kind !== "group") return { id, word: r.kind === "unknown" ? w.unknown : w.other };
    const bot = botOf(slice, key);
    if (bot !== null) return { id, key: bot, nodes, names, before: w.consumer.construct, kind: w.consumer.construct };
    if (slice === "consumers") { const [kind, ...rest] = key.split("/"); return { id, word: [w.consumer[kind] ?? kind, rest.join("/")].filter(Boolean).join(" · ") }; }
    if (slice === "nodes" || slice === "identities") return { id, key, nodes: slice === "nodes" ? [] : nodes, names, before: null, kind: w.group[slice] };
    return { id, word: slice === "sources" ? w.source[key] ?? key : r.name ?? key };
  }), nodeName);
}
/** The lines of one level under one row. A bot's name comes from the store its line came from. */
export function lineLabels(lines: readonly Line[], all: readonly NodeReply[]): Map<string, Label> {
  const w = wording.telemetry, bots = namesIn(all, "consumers");
  return labelled(lines.map((l): Thing | Word => {
    const { id, key, level } = l;
    if (level === "call") return { id, word: l.rest ? w.unlisted : `${timeLabel(l.at!)} · ${l.title}` };
    if (key === "unknown") return { id, word: w.unknown };
    if (level === "stage") return { id, word: w.stage[key] ?? key };
    // The kind of a helper is its name.
    if (level === "agent") return { id, word: key === "main" ? w.itself : l.title ?? key };
    const one = { id, key, nodes: [l.node], kind: level === "session" ? w.consumer.session : w.task };
    const names = (name: string | null) => (name === null ? [] : [[l.node, name] as const]);
    // `bot/<id>` and `bot/<id>/<key>`; the key may have a `/` too.
    const [, bot, own] = level === "task" ? /^bot\/([^/]+)(?:\/(.+))?$/s.exec(key) ?? [] : [];
    if (bot === undefined) return { ...one, names: names(l.title), before: null };
    const name = l.store === null ? null : bots(l.store, CONSTRUCT + bot);
    return { ...one, names: names(name ?? `${w.consumer.construct} · ${shortId(bot)}`), before: null, short: own?.slice(-6), after: own === undefined ? w.rounds : l.title ?? own };
  }), nodeNames(all));
}

// ---- the view ---------------------------------------------------------------------------------------

export interface Column { from: number; to: number; sum: Sum; value: number | null; gap: boolean; /** What may be too low, by metric. */ gaps: Gaps; /** No node has data of this time. */ noData: boolean }
export interface Row {
  id: string;
  key: string;
  name: string | null;
  /** The same by node: two may call one thing by different names. */
  names: [node: string, name: string][];
  kind: "group" | "unknown" | "other";
  sum: Sum;
  value: number | null;
  gap: boolean;
  /** Whole percent, or null when there is no total. */
  share: number | null;
  /** The nodes that have it. */
  nodes: string[];
}
export interface View {
  columns: Column[];
  rows: Row[];
  total: Sum;
  value: number | null;
  gap: boolean;
  /** Any gap at all: every share is then an approximation. */
  approx: boolean;
  /** Replied with an error. */
  missing: { name: string; error: string }[];
  waiting: string[];
  /** The latest start of data within the period. */
  since: number | null;
  answered: number;
}

/** Whole percents of `values`. Exact ones add up to 100 (largest remainder). */
export function shares(values: readonly (number | null)[], total: number | null, exact: boolean): (number | null)[] {
  if (!total) return values.map(() => null);
  const raw = values.map((v) => (v === null ? null : (v / total) * 100));
  if (!exact || raw.some((v) => v === null)) return raw.map((v) => (v === null ? null : Math.round(v)));
  const out = raw.map((v) => Math.floor(v! + 1e-9));
  const left = 100 - out.reduce((a, b) => a + b, 0);
  raw.map((v, i) => [v! - out[i], i] as const).sort((a, b) => b[0] - a[0] || a[1] - b[1]).slice(0, Math.max(0, left)).forEach(([, i]) => out[i]++);
  return out;
}

/** The replies that count: of two servers over one store the first. */
export function onceEach(replies: readonly NodeReply[]): NodeReply[] {
  const seen = new Set<string>();
  return replies.filter((r) => {
    if (!r.report) return true;
    if (seen.has(r.report.store_id)) return false;
    seen.add(r.report.store_id);
    return true;
  });
}

/** Of what is known of `nodes`: whether some other node is away, and whether calls of theirs are not in the USD. */
export function coverOf(from: number, all: readonly NodeReply[], nodes: readonly string[]): { away: boolean; usd: boolean } {
  const replies = onceEach(all);
  return { away: replies.some((r) => !r.report), usd: replies.some((r) => nodes.includes(r.id) && !!r.report && gapOf(r.report.coverage, "usd", from)) };
}

/** Everything the screen shows of one period, for one slice and metric. Asks nobody. */
export function buildView(edges: readonly number[], all: readonly NodeReply[], slice: Slice, metric: Metric): View {
  const replies = onceEach(all);
  const ok = replies.filter((r): r is NodeReply & { report: UsageReport } => !!r.report);
  const missing = replies.filter((r) => r.error !== undefined && !r.report).map((r) => ({ name: r.name, error: r.error! }));
  const waiting = replies.filter((r) => !r.report && r.error === undefined).map((r) => r.name);
  const away = missing.length + waiting.length > 0;
  const nodeGap = new Map(ok.map((r) => [r.id, gapOf(r.report.coverage, metric, edges[0])]));
  /** Such a gap has no place in time; one that begins with the data has. */
  const placeless = (m: Metric) => away || ok.some((r) => gapOf({ ...r.report.coverage, from: 0 }, m, edges[0]));
  const everywhere = METRICS.map((m) => [m, placeless(m)] as const);

  const columns = edges.slice(0, -1).map((from, i): Column => {
    const has = ok.filter((r) => begin(r.report.coverage) < edges[i + 1]);
    const sum = has.reduce((s, r) => (r.report.buckets[i] ? addCell(s, r.report.header, r.report.buckets[i]) : s), emptySum());
    const late = ok.some((r) => begin(r.report.coverage) > from);
    const gaps = Object.fromEntries(everywhere.map(([m, all]) => [m, all || late || sum.gaps[m]])) as Gaps;
    return { from, to: edges[i + 1], sum, value: valueOf(sum, metric), noData: !has.length, gap: gaps[metric], gaps };
  });

  const total = ok.reduce((s, r) => addCell(s, r.report.header, r.report.total), emptySum());
  const rows = new Map<string, Row>(), named = namesIn(all, slice);
  const put = (id: string, kind: Row["kind"], key: string, name: string | null, node: string, header: readonly string[], cell: UsageCell) => {
    const row = rows.get(id) ?? { id, key, name: null, names: [], kind, sum: emptySum(), value: null, gap: false, share: null, nodes: [] };
    row.name ??= name;
    if (name !== null) row.names.push([node, name]);
    if (!row.nodes.includes(node)) row.nodes.push(node);
    addCell(row.sum, header, cell);
    rows.set(id, row);
  };
  for (const r of ok) {
    const { header, groups, store_id, total: all } = r.report;
    if (slice === "nodes") { put(`node:${store_id}`, "group", r.id, r.name, r.id, header, all); continue; }
    for (const g of groups[slice].rows) put(`key:${g.key}`, g.key === "unknown" ? "unknown" : "group", g.key, g.name ?? named(store_id, g.key), r.id, header, g.cell);
    const other = groups[slice].other;
    if (other) put("other", "other", "other", null, r.id, header, other.cell);
  }
  const folds = slice === "nodes" ? [] : ok.filter((r) => r.report.groups[slice].other).map((r) => r.id);
  const list = [...rows.values()];
  for (const row of list) {
    row.value = valueOf(row.sum, metric);
    row.gap = row.sum.gaps[metric]
      || (slice === "nodes" ? !!nodeGap.get(row.nodes[0]) : away || [...nodeGap.values()].some(Boolean))
      // Another node may have it among its `other`.
      || (row.kind === "group" && folds.some((id) => !row.nodes.includes(id)));
  }
  const value = valueOf(total, metric);
  const gap = away || [...nodeGap.values()].some(Boolean) || total.gaps[metric];
  const approx = gap || list.some((r) => r.gap || r.value === null);
  list.sort((a, b) => Number(a.kind === "other") - Number(b.kind === "other") || (b.value ?? -1) - (a.value ?? -1) || (a.name ?? a.key).localeCompare(b.name ?? b.key));
  shares(list.map((r) => r.value), value, !approx).forEach((s, i) => { list[i].share = s; });
  const starts = ok.map((r) => r.report.coverage.from).filter((f): f is number => f !== null && f > edges[0]);
  return { columns, rows: list, total, value, gap, approx, missing, waiting, since: starts.length ? Math.max(...starts) : null, answered: ok.length };
}

/** Tokens per stage and the overhead of some reports: percent of the known total, and the part nobody can name. */
export function overheadOf(replies: readonly NodeReply[]): { stages: { stage: string; share: number }[]; overhead: number; unknown: number } | null {
  const by = new Map<string, number>();
  for (const r of onceEach(replies)) for (const g of r.report?.groups.stages.rows ?? [])
    by.set(g.key, (by.get(g.key) ?? 0) + (valueOf(sumOf(r.report!.header, g.cell), "tokens") ?? 0));
  const all = [...by.values()].reduce((a, b) => a + b, 0);
  if (!all) return null;
  const share = (n: number) => (n / all) * 100;
  const rank = (s: string) => { const i = STAGES.indexOf(s); return i < 0 ? STAGES.length : i; };
  return {
    stages: [...by].filter(([, n]) => n > 0).map(([stage, n]) => ({ stage, share: share(n) })).sort((a, b) => rank(a.stage) - rank(b.stage)),
    overhead: share([...by].reduce((a, [s, n]) => (s === "execution" || s === "unknown" ? a : a + n), 0)),
    unknown: share(by.get("unknown") ?? 0),
  };
}

// ---- the period: local days --------------------------------------------------------------------------

/** Local dates `YYYY-MM-DD`, both included. */
export interface Period { from: string; to: string }
/** What a node keeps. */
export const MAX_DAYS = 400;
const DAILY = 45;

const pad = (n: number) => String(n).padStart(2, "0");
export const dayOf = (d: Date) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
/** Midnight of a local date, `plus` days on: by the calendar, so a day of 23 or 25 hours is one day. */
export const midnight = (day: string, plus = 0) => { const [y, m, d] = day.split("-").map(Number); return new Date(y, m - 1, d + plus); };
export const daysIn = (p: Period) => Math.round((Date.UTC(...ymd(p.to)) - Date.UTC(...ymd(p.from))) / 86_400_000) + 1;
const ymd = (day: string): [number, number, number] => { const [y, m, d] = day.split("-").map(Number); return [y, m - 1, d]; };

export const lastDays = (n: number, now = new Date()): Period => ({ from: dayOf(midnight(dayOf(now), 1 - n)), to: dayOf(now) });
/** The period before or after, as long; never beyond today. */
export function shifted(p: Period, by: 1 | -1, now = new Date()): Period {
  const n = daysIn(p), to = dayOf(midnight(p.to, n * by));
  return to > dayOf(now) ? lastDays(n, now) : { from: dayOf(midnight(p.from, n * by)), to };
}
const DAY = /^\d{4}-\d{2}-\d{2}$/;
export const validPeriod = (p: Period) => DAY.test(p.from) && DAY.test(p.to) && daysIn(p) >= 1 && daysIn(p) <= MAX_DAYS;

/** The bounds of the columns: days, above 45 days weeks (the last one may be shorter). */
export function edgesOf(p: Period): number[] {
  const n = daysIn(p), step = n > DAILY ? 7 : 1;
  const out: number[] = [];
  for (let i = 0; i < n; i += step) out.push(midnight(p.from, i).getTime());
  return [...out, midnight(p.to, 1).getTime()];
}

const dayMonth = (d: Date) => `${d.getDate()} ${wording.telemetry.months[d.getMonth()]}`;
/** `21 – 27 DEC 2026`. */
export function periodLabel(p: Period): string {
  const a = midnight(p.from), b = midnight(p.to);
  if (p.from === p.to) return `${dayMonth(b)} ${b.getFullYear()}`;
  const start = a.getFullYear() !== b.getFullYear() ? `${dayMonth(a)} ${a.getFullYear()}` : a.getMonth() !== b.getMonth() ? dayMonth(a) : `${a.getDate()}`;
  return `${start} – ${dayMonth(b)} ${b.getFullYear()}`;
}
const lastDay = (c: { from: number; to: number }) => { const d = new Date(c.to); return new Date(d.getFullYear(), d.getMonth(), d.getDate() - 1); };
/** Under a column: `MON 21`; a week by its first day, `21 DEC`. */
export function tickLabel(c: { from: number; to: number }, week: boolean): string {
  const d = new Date(c.from);
  return week ? dayMonth(d) : `${wording.telemetry.weekdays[d.getDay()]} ${d.getDate()}`;
}
/** In the callout: `FRI 25 DEC`, `21 – 27 DEC`. */
export function columnLabel(c: { from: number; to: number }): string {
  const a = new Date(c.from), b = lastDay(c);
  if (dayOf(a) === dayOf(b)) return `${wording.telemetry.weekdays[a.getDay()]} ${dayMonth(a)}`;
  return `${a.getMonth() === b.getMonth() ? a.getDate() : dayMonth(a)} – ${dayMonth(b)}`;
}
export const dateLabel = (ms: number) => { const d = new Date(ms); return `${dayMonth(d)} ${d.getFullYear()}`; };
export const timeLabel = (ms: number) => { const d = new Date(ms); return `${dayMonth(d)} ${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`; };

// ---- figures --------------------------------------------------------------------------------------------

export const UNKNOWN = "—";
const grouped = (n: number) => String(Math.round(n)).replace(/\B(?=(\d{3})+$)/g, ",");
const UNITS: [number, string][] = [[1e9, "B"], [1e6, "M"], [1e3, "K"]];
/** One unit for a whole table, after its largest figure; 1 for plain numbers. */
export const unitFor = (max: number | null) => UNITS.find(([n]) => (max ?? 0) >= n)?.[0] ?? 1;
/** `12.40M` in the table's unit; a figure that would read 0.00 there takes its own. */
export function tokens(n: number | null, unit = unitFor(n)): string {
  if (n === null) return UNKNOWN;
  if (n > 0 && unit > 1 && n / unit < 0.005) unit = unitFor(n);
  return unit === 1 ? grouped(n) : `${(n / unit).toFixed(2)}${UNITS.find(([u]) => u === unit)![1]}`;
}
export function usd(n: number | null): string {
  if (n === null) return UNKNOWN;
  if (n > 0 && n < 0.01 * MICRO) return "<$0.01";
  const [whole, cents] = (n / MICRO).toFixed(2).split(".");
  return `$${whole.replace(/\B(?=(\d{3})+$)/g, ",")}.${cents}`;
}
export function duration(ms: number | null): string {
  if (ms === null) return UNKNOWN;
  if (ms > 0 && ms < 1000) return `${Math.round(ms)}ms`;
  if (ms < 59_950) return ms === 0 ? "0s" : `${(ms / 1000).toFixed(1)}s`;
  const s = Math.round(ms / 1000), h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60);
  return h ? `${grouped(h)}h ${pad(m)}m` : `${m}m ${pad(s % 60)}s`;
}
export const count = (n: number | null) => (n === null ? UNKNOWN : grouped(n));
export function figure(m: Metric, n: number | null, unit?: number): string {
  return m === "tokens" ? tokens(n, unit) : m === "usd" ? usd(n) : m === "calls" ? count(n) : duration(n);
}
/** Nothing rounded away: the short form where it says it all, else every digit. */
export function exact(m: Metric, n: number | null): string {
  if (n === null || m !== "tokens") return figure(m, n);
  const unit = unitFor(n);
  return unit > 1 && n % (unit / 100) === 0 ? tokens(n, unit) : grouped(n);
}
/** A figure that may be too low. */
export const atLeast = (text: string, gap: boolean) => (gap && text !== UNKNOWN ? `≥ ${text}` : text);
export const shareText = (share: number | null, value: number | null, approx: boolean) =>
  share === null ? UNKNOWN : `${approx ? "~" : ""}${share === 0 && value ? "<1" : share}%`;

// ---- the axis --------------------------------------------------------------------------------------------

const S = 1000, M = 60 * S, H = 60 * M;
const TIME_STEPS = [S, 2 * S, 5 * S, 10 * S, 15 * S, 30 * S, M, 2 * M, 5 * M, 10 * M, 15 * M, 30 * M, H, 2 * H, 3 * H, 6 * H, 12 * H];
/** Round steps from 0 to above the highest column, seven lines at most. */
export function axisOf(m: Metric, max: number | null): { top: number; ticks: number[] } {
  const v = max && max > 0 ? max : 0;
  const lines = 6;
  let step = m === "time" ? TIME_STEPS.find((s) => v / s <= lines) : undefined;
  if (!step) {
    const base = m === "time" ? H : m === "usd" ? MICRO : 1;
    const rough = Math.max(v / base / lines, m === "usd" ? 0.01 : 1);
    const pow = 10 ** Math.floor(Math.log10(rough) + 1e-9);
    step = [1, 2, 2.5, 5, 10].map((k) => k * pow).find((s) => s >= rough - 1e-9 && (base > 1 || Number.isInteger(s)))! * base;
  }
  const n = Math.max(1, Math.ceil(v / step - 1e-9));
  return { top: n * step, ticks: Array.from({ length: n + 1 }, (_, i) => i * step!) };
}
export function axisLabel(m: Metric, n: number, top: number): string {
  if (m === "usd") return `$${top >= 10 * MICRO ? +(n / MICRO).toFixed(1) : (n / MICRO).toFixed(2)}`;
  if (m === "time") {
    if (top >= H) return `${+(n / H).toFixed(1)}h`;
    return top >= M ? `${+(n / M).toFixed(1)}m` : `${n / S}s`;
  }
  const unit = unitFor(top);
  return unit === 1 ? grouped(n) : `${+(n / unit).toFixed(2)}${UNITS.find(([u]) => u === unit)![1]}`;
}

/** Whole blocks of a column: none for nothing, at least one for anything. */
export const blocksLit = (value: number | null, top: number, blocks: number) =>
  !value || value <= 0 || top <= 0 ? 0 : Math.min(blocks, Math.max(1, Math.round((value / top) * blocks)));

// ---- the detail ---------------------------------------------------------------------------------------------

/** A row opens into tasks, each into its conversations, their agents, stages and at last the calls. */
export const LEVELS = ["task", "session", "agent", "stage", "call"] as const;
export type Level = (typeof LEVELS)[number];

export const SORTS: Record<Metric, UsageSort> = { tokens: "tokens", usd: "est", calls: "calls", time: "ms" };
const WHERE: Record<Exclude<Slice, "nodes">, keyof UsageWhere> = { identities: "identity", providers: "provider", models: "model", consumers: "consumer", sources: "source" };
/** What narrows the detail to a group; a node's own row is all that node has. */
export const whereOf = (slice: Slice, key: string): UsageWhere => (slice === "nodes" ? {} : { [WHERE[slice]]: key });

/** A line of the detail, the same for a level and for a call. */
export interface Line {
  id: string; node: string; /** The store of the reply it came with: names are taken from there only. */ store: string | null; level: Level; key: string; title: string | null; project: string | null; stage: string | null; mark: string | null;
  at: number | null; rest: boolean; sum: Sum;
  /** Lines stand from high to low by it. */
  order: number;
}
export function rowLine(under: string, node: string, level: Level, header: readonly string[], r: UsageRow, metric: Metric, store: string | null = null): Line {
  const sum = sumOf(header, r.cell);
  return { id: `${under}/${node}|${r.key}`, node, store, level, key: r.key, title: r.title, project: r.project, stage: null, mark: null, at: null, rest: false, sum, order: valueOf(sum, metric) ?? -1 };
}
export function callLine(under: string, node: string, c: UsageCall): Line {
  const no = (v: number | null) => v === null;
  const sum: Sum = {
    in: c.in, out: c.out, cr: c.cr, cw: c.cw, calls: c.rest ? null : 1, ms: c.ms, est: c.est, paid: c.paid, rest: null, rest_ms: null, rest_est: null,
    gaps: { tokens: no(c.in) || no(c.out) || no(c.cr) || no(c.cw), usd: no(c.est), calls: c.rest, time: no(c.ms) },
  };
  return { id: `${under}/${node}|${c.id}`, node, store: null, level: "call", key: c.id, title: c.model, project: null, stage: c.stage, mark: c.mark, at: c.at, rest: c.rest, sum, order: c.at };
}
export interface Page { lines: Line[]; cursor: string | null }

/**
 * Pages of several nodes as one list. A node with more to give may still have a
 * line above another node's: what is below its last line waits for the next page.
 */
export function mergePages(pages: readonly Page[]): { lines: Line[]; more: boolean } {
  const open = pages.filter((p) => p.cursor !== null && p.lines.length);
  const floor = open.length ? Math.max(...open.map((p) => p.lines[p.lines.length - 1].order)) : -Infinity;
  const lines = pages.flatMap((p) => p.lines).filter((l) => l.order >= floor).sort((a, b) => b.order - a.order);
  return { lines, more: pages.some((p) => p.cursor !== null) };
}
/** Whom to ask for the next page: who has nothing left that waits. */
export const nextOf = (pages: readonly Page[]): number[] => {
  const shown = new Set(mergePages(pages).lines);
  return pages.flatMap((p, i) => (p.cursor !== null && p.lines.every((l) => shown.has(l)) ? [i] : []));
};
