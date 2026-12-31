/**
 * Bots that may spend for nothing (#225): a hint where to look, worked out of
 * what the nodes say their runs were for (`deck.usage.bots`). Pure; asking is
 * telemetryLoad.ts. It counts runs that ended and asked the model. What only the
 * bot says it did, checks without a model, waiting and a full cache are no sign.
 * Why these thresholds: docs/adr/0019-usage.md.
 */
import { addCell, emptySum, shortId, sumOf, type Sum } from "./telemetry";
import { wording } from "./lexicon/copy";
import type { UsageBotPart, UsageBotRow, UsageBots } from "./usage-rpc";

export const WASTE = {
  /** Asked the model and found nothing new: so many, this share of all, and so often in 24 hours. */
  idle: { runs: 10, share: 0.5, perDay: 6 },
  /** Repeated work that had failed or was cut. */
  again: { runs: 5, share: 0.3 },
  failed: { runs: 5, share: 0.3 },
  /** Below this many runs there is too little to tell. */
  enough: 10,
  /** Calls that no run, or no known end, is behind: above this share the runs do not stand for the bot. */
  untied: 0.2,
} as const;
const DAY = 86_400_000;

/** What one node said of its bots: its reply, why there is none, or neither yet. */
export interface BotsReply { node: string; reply?: UsageBots; error?: string }

export type Sign = "idle" | "again" | "failed";
/** Why there is too little: runs that ended, notes that begin late, calls of no known run. */
export type Little = { why: "few"; runs: number } | { why: "late"; since: number } | { why: "untied"; share: number };
export interface Judged {
  /** By node and bot: the same bot on two nodes is two. */
  id: string;
  node: string;
  bot: string;
  name: string | null;
  signs: { sign: Sign; runs: number }[];
  little: Little[];
  /** Runs that ended and asked the model; each share is of them. */
  asked: number;
  /** Of them, those that did something, by the bot's word or confirmed, and those that wait. */
  done: number;
  waits: number;
  looks: number;
  /** When it last ran or looked. */
  last: number | null;
  /** Runs without anything new in 24 hours. */
  perDay: number;
  /** The time the node knows this bot for within the period; at the latest until now. */
  covered: { from: number; to: number; ms: number };
  /** What the runs behind the signs spent; each once, whatever speaks against it. */
  spent: Sum;
  total: Sum;
}
export interface Waste {
  /** The largest estimate first, those without any price last. */
  found: Judged[];
  /** No sign, and enough to say so. */
  clear: Judged[];
  /** No sign, but too little to say so. */
  little: Judged[];
  waiting: string[];
  failed: { node: string; error: string }[];
  /** Bots that did not fit into a reply. */
  more: number;
  /** Told of no bot, and their notes begin within the period, or not yet: what ran before is not known. */
  late: { node: string; since: number | null }[];
}

const ended = (r: UsageBotRow) => r.why !== "service" && r.out !== "running" && r.out !== "unknown";
const IS: Record<Sign, (r: UsageBotRow) => boolean> = { idle: (r) => r.out === "nothing", again: (r) => r.again, failed: (r) => r.out === "failed" };
const runsOf = (rows: readonly UsageBotRow[]) => rows.reduce((a, r) => a + r.asked, 0);

function judge(node: string, all: UsageBots, b: UsageBotPart, period: { from: number; to: number }): Judged {
  const rows = b.rows.filter((r) => ended(r) && r.asked > 0), asked = runsOf(rows);
  const of = (sign: Sign) => runsOf(rows.filter(IS[sign]));
  const from = Math.max(period.from, all.since ?? 0, b.first ?? 0), to = Math.max(from, Math.min(period.to, all.now)), ms = to - from;
  // A bot of an hour has no day yet: what it did is all of that day.
  const days = Math.max(ms, DAY) / DAY;
  const signs = (["idle", "again", "failed"] as const).flatMap((sign) => {
    const runs = of(sign), at = WASTE[sign];
    const is = runs >= at.runs && runs >= at.share * asked && (sign !== "idle" || runs >= WASTE.idle.perDay * days);
    return is ? [{ sign, runs }] : [];
  });
  const total = sumOf(all.header, b.total);
  // Added up as they are: a row stands once in it, though it may both repeat and fail.
  const spent = rows.filter((r) => signs.some((s) => IS[s.sign](r))).reduce((s, r) => addCell(s, all.header, r.cell), emptySum());

  const little: Little[] = [], calls = (cell: UsageBotRow["cell"]) => sumOf(all.header, cell).calls ?? 0;
  const lost = calls(b.untied) + b.rows.filter((r) => r.out === "unknown").reduce((a, r) => a + calls(r.cell), 0);
  // One that never asked a model has spent nothing: that needs no more runs to be told.
  if (total.calls || total.gaps.calls || asked) {
    if (asked < WASTE.enough) little.push({ why: "few", runs: asked });
    // How many there are is not always said: then they are not few.
    const share = total.calls ? lost / total.calls : 0;
    if (share > WASTE.untied || sumOf(all.header, b.untied).gaps.calls) little.push({ why: "untied", share });
    if (all.since !== null && all.since > period.from && ms < DAY) little.push({ why: "late", since: all.since });
  }
  return {
    id: `${node}|${b.bot}`, node, bot: b.bot, name: b.name, signs, little, asked, looks: b.looks, last: b.last,
    done: runsOf(rows.filter((r) => r.out === "confirmed" || r.out === "said")), waits: runsOf(rows.filter((r) => r.out === "waits")),
    perDay: of("idle") / days, covered: { from, to, ms }, spent, total,
  };
}

/** What the nodes on screen say of the period; of two servers over one store only one is asked. */
export function wasteOf(replies: readonly BotsReply[], period: { from: number; to: number }): Waste {
  const all = replies.flatMap(({ node, reply }) => (reply ? reply.bots.map((b) => judge(node, reply, b, period)) : []));
  const cost = (j: Judged) => j.spent.est ?? -1;
  return {
    found: all.filter((j) => j.signs.length).sort((a, b) => cost(b) - cost(a) || b.asked - a.asked || a.id.localeCompare(b.id)),
    clear: all.filter((j) => !j.signs.length && !j.little.length),
    little: all.filter((j) => !j.signs.length && j.little.length),
    waiting: replies.filter((r) => !r.reply && r.error === undefined).map((r) => r.node),
    failed: replies.flatMap((r) => (r.error !== undefined && !r.reply ? [{ node: r.node, error: r.error }] : [])),
    more: replies.reduce((a, r) => a + (r.reply?.more ?? 0), 0),
    late: replies.flatMap(({ node, reply: r }) => (r && !r.bots.length && !r.more && (r.since === null || r.since > period.from) ? [{ node, since: r.since }] : [])),
  };
}

/** Their names; two of one name on one node are told apart by their ids. (The node stands beside it.) */
export function wasteNames(found: readonly Judged[]): Map<string, string> {
  const name = (j: Judged) => j.name ?? `${wording.telemetry.consumer.construct} · ${shortId(j.bot)}`;
  const same = (a: Judged, b: Judged) => a.node === b.node && name(a) === name(b);
  return new Map(found.map((j) => [j.id, found.some((o) => o !== j && same(o, j)) ? `${name(j)} · ${shortId(j.bot)}` : name(j)]));
}
