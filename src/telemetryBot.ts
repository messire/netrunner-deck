/**
 * What a bot's spend was for (#219): what its nodes say of its runs, put
 * together, and the few figures above its lines. Pure; asking is
 * telemetryLoad.ts. A cost over results is told only where both are known.
 */
import { wording } from "./lexicon/copy";
import { UNKNOWN, addCell, atLeast, count, type coverOf, emptySum, timeLabel, usd, valueOf, type Metric, type Sum } from "./telemetry";
import type { UsageBot, UsageBotOut, UsageBotWhy } from "./usage-rpc";

/** What one node said of the bot: its reply, why there is none, or neither yet. */
export interface BotReply { node: string; reply?: UsageBot; error?: string }

/** The runs of one cause and one outcome, on all nodes. */
export interface BotLine { id: string; why: UsageBotWhy | null; again: boolean; out: UsageBotOut; runs: number; asked: number; sum: Sum }
export interface BotSum {
  answered: number;
  waiting: boolean;
  failed: { node: string; error: string }[];
  lines: BotLine[];
  total: Sum;
  /** Calls no run is known for; null: none. */
  untied: Sum | null;
  looks: number;
  results: number;
  /** What became of the results it reported itself, by the server's codes; null: no program looks for them. */
  proofs: Record<string, number> | null;
  /** Some node notes runs. */
  noted: boolean;
  /** The latest time within the period from which a node does; what was before it is not known. */
  since: number | null;
  /** A node that has noted no run at all. */
  silent: boolean;
}

/** The figures of a bot stand for all it did: every node said what its runs were for. */
const whole = (s: BotSum) => !s.waiting && !s.failed.length;

/** All nodes together. Beside one that says so, what the bot reported on a node that does not is looked for by nobody. */
function proofsOf(replies: readonly UsageBot[]): Record<string, number> | null {
  if (!replies.some((r) => r.proofs)) return null;
  const all: Record<string, number> = {};
  for (const r of replies) {
    const none = r.rows.reduce((a, l) => a + (l.out === "said" && l.why !== "service" ? l.runs : 0), 0);
    for (const [code, n] of Object.entries(r.proofs ?? { none })) if (n) all[code] = (all[code] ?? 0) + n;
  }
  return all;
}

/** The reports in words, in the order of the words; `open`: only those that are not confirmed. */
function proofText(proofs: Record<string, number> | null, open: boolean): string {
  const w = wording.telemetry.bot, known = Object.keys(w.proof), codes = Object.keys(proofs ?? {});
  const order = [...known.filter((c) => codes.includes(c)), ...codes.filter((c) => !known.includes(c)).sort()];
  return order.filter((c) => !open || c !== "there").map((c) => w.proof[c]?.(proofs![c]) ?? w.proofOther(proofs![c], c)).join(" · ");
}

export function botSum(replies: readonly BotReply[], from: number): BotSum {
  const ok = replies.flatMap((r) => (r.reply ? [r.reply] : []));
  const lines = new Map<string, BotLine>(), total = emptySum(), untied = emptySum();
  for (const r of ok) {
    addCell(total, r.header, r.total);
    addCell(untied, r.header, r.untied);
    for (const { why, again, out, runs, asked, cell } of r.rows) {
      const id = `${why}|${again}|${out}`;
      const line = lines.get(id) ?? { id, why, again, out, runs: 0, asked: 0, sum: emptySum() };
      line.runs += runs; line.asked += asked;
      addCell(line.sum, r.header, cell);
      lines.set(id, line);
    }
  }
  const proofs = proofsOf(ok);
  const starts = ok.flatMap((r) => (r.since === null ? [] : [r.since]));
  const late = starts.filter((s) => s > from);
  return {
    answered: ok.length,
    waiting: replies.some((r) => !r.reply && r.error === undefined),
    failed: replies.flatMap((r) => (r.error !== undefined && !r.reply ? [{ node: r.node, error: r.error }] : [])),
    lines: [...lines.values()],
    total,
    untied: valueOf(untied, "tokens") || untied.calls || Object.values(untied.gaps).some(Boolean) ? untied : null,
    looks: ok.reduce((a, r) => a + r.looks, 0),
    results: ok.reduce((a, r) => a + r.results, 0) + (proofs?.there ?? 0),
    proofs,
    noted: starts.length > 0,
    since: late.length ? Math.max(...late) : null,
    silent: starts.length < ok.length,
  };
}
/** The lines from high to low, as the rest of the table stands. */
export const botLines = (s: BotSum, m: Metric): BotLine[] => [...s.lines].sort((a, b) => (valueOf(b.sum, m) ?? -1) - (valueOf(a.sum, m) ?? -1) || a.id.localeCompare(b.id));

/** A line's name and, smaller, what stands behind it. */
export function botLineText(l: BotLine): { name: string; note: string } {
  const w = wording.telemetry;
  return {
    name: [l.why === null ? w.bot.noWhy : w.bot.why[l.why] ?? l.why, l.again ? w.mark.retry : null, w.bot.out[l.out] ?? l.out].filter(Boolean).join(" · "),
    // Only a look that changed nothing is watching: a round that did something is work, whatever woke it.
    note: [l.why === "time" && l.out === "nothing" ? w.stage.monitoring.toLowerCase() : null, w.bot.runs(l.runs), w.bot.asked(l.asked)].filter(Boolean).join(" · "),
  };
}

/** Nothing is missing (`coverOf`). */
const FULL: ReturnType<typeof coverOf> = { away: false, usd: false };

/** The cost of one confirmed result, or why nobody can tell it. */
export function costPerResult(s: BotSum, cover = FULL): { cost: number; gap: boolean } | { why: string } {
  const w = wording.telemetry.bot;
  // (Its results could make the cost lower, so not even "at least" would hold.)
  if (!whole(s) || cover.away) return { why: w.notAll };
  if (s.since !== null) return { why: w.lateSince(timeLabel(s.since)) };
  if (s.silent) return { why: w.notNoted };
  // One that is still looked for, or could not be, may be a result too.
  const open = proofText(s.proofs, true);
  if (open) return { why: w.notCovered(open) };
  if (!s.results) return { why: s.lines.some((l) => l.out === "said" && l.runs) ? w.onlySaid : w.noResult };
  if (s.total.est === null) return { why: w.noPrice };
  return { cost: s.total.est / s.results, gap: s.total.gaps.usd || cover.usd };
}

export const pc = (part: number, of: number, gap = false) => {
  if (!of) return UNKNOWN;
  const n = (part / of) * 100;
  return `${gap ? "~" : ""}${n > 0 && n < 1 ? "<1" : n > 99 && n < 100 ? ">99" : Math.round(n)}%`;
};
export interface Fact { head: string; figure: string; more: string }
/** The summary: every figure with what it is made of. `period`: the bounds it holds for. */
export function botFacts(s: BotSum, period: string, cover = FULL): Fact[] {
  const w = wording.telemetry, b = w.bot;
  /** What was before the notes began is missing, and what a node that said nothing knows. */
  const low = s.since !== null || s.silent || !whole(s) || cover.away;
  const noted = (n: number) => (!n && !s.noted ? w.noData : atLeast(count(n), low));
  const over = (ls: BotLine[], of: "runs" | "asked") => ls.reduce((a, l) => a + l[of], 0);
  const ended = s.lines.filter((l) => l.out !== "running" && l.out !== "unknown"), idle = ended.filter((l) => l.out === "nothing");
  const spent = idle.reduce<{ est: number | null; gap: boolean }>((a, l) => ({ est: l.sum.est === null ? a.est : (a.est ?? 0) + l.sum.est, gap: a.gap || l.sum.gaps.usd }), { est: null, gap: false });
  const lost = over(s.lines.filter((l) => l.out === "unknown"), "runs");
  const { in: fresh, cr, cw } = s.total, all = valueOf(s.total, "tokens"), gap = s.total.gaps.tokens || low;
  const per = costPerResult(s, cover);
  const [n, of] = [over(idle, "runs"), over(ended, "runs")];
  return [
    { head: b.heads.runs, figure: noted(over(s.lines, "runs")), more: s.noted ? [b.asked(over(s.lines, "asked")), lost ? b.lost(lost) : null].filter(Boolean).join(" · ") : "" },
    { head: b.heads.looks, figure: noted(s.looks), more: "" },
    { head: b.heads.idle, figure: of ? pc(n, of, low) : w.noData, more: of ? [b.idleOf(count(n), count(of)), b.asked(over(idle, "asked")), n ? atLeast(usd(spent.est), spent.gap) : null].filter(Boolean).join(" · ") : "" },
    { head: b.heads.results, figure: noted(s.results), more: proofText(s.proofs, false) },
    { head: b.heads.perResult, figure: "why" in per ? w.noData : atLeast(usd(per.cost), per.gap), more: "why" in per ? per.why : b.formula(atLeast(usd(s.total.est), per.gap), count(s.results), period) },
    { head: w.heads.cr, figure: cr === null || !all ? w.noData : pc(cr, all, gap), more: cr === null || !all ? "" : b.cacheOf(pc(cr, (fresh ?? 0) + cr + (cw ?? 0), gap)) },
  ];
}
