import { grouped, linesOf, placed, unsettledOf, type ConstructNode, type Hold, type HoldState, type Placed } from "./constructs";
import { wording } from "./lexicon/copy";

/**
 * What of the bots waits for the user (#121): one list over every node. A hold (a call ICE asks about, a question, a task
 * that takes too long) is answered here; more rights, writes nobody knows the end of and a chat's question are told as
 * what they are and lead to where they are settled. What waits for someone else is never among them (`waitingFor`).
 */
export type DecisionKind = Hold["kind"] | "rights" | "writes" | "chat";
export interface Decision {
  /** Node, bot and question: the same hold id on two bots stays two. */
  id: string; kind: DecisionKind;
  node: string; nodeName: string; botId: string; botName: string;
  /** The bot's version when it was read: an answer names it. */ version: number;
  /** `null`: its node does not say since when. */
  at_ms: number | null; due: number | null;
  /** One line: what is asked. */
  ask: string;
  /** `now`: it waits; `later`: the user put it off; `lost`: no contact with its node, so nobody knows. */
  state: "now" | "later" | "lost";
  /** How many of them: a bot's writes are one row. */
  n: number;
  hold: Hold | null; pane: string | null;
}

/** So close its time is urgent. */
const SOON = 24 * 3_600_000;
const line = (s: string) => s.replace(/\s+/g, " ").trim();

/** Pure. One hold in one line: the command, or the question. */
export function askOf(h: Hold): string {
  const c = h.call ?? {};
  const said = typeof c.command === "string" ? c.command : typeof c.question === "string" ? c.question : null;
  if (said) return line(said);
  return h.kind === "call" ? line([h.tool, ...linesOf(c)].join(" ")) : line(h.risk || h.advice || h.tool);
}

/** Pure. Every one of them, as the nodes tell it; not sorted. */
export function decisionsOf(nodes: ConstructNode[]): Decision[] {
  const w = wording.constructs;
  return placed(nodes).flatMap((x): Decision[] => {
    const { bot, node } = x;
    const lost = node.error !== null;
    const base = { node: node.id, nodeName: node.name, botId: bot.id, botName: bot.name, version: bot.version, at_ms: null, due: null, state: lost ? "lost" as const : "now" as const, n: 1, hold: null, pane: null };
    const writes = unsettledOf(x);
    return [
      ...node.holds.filter((h) => h.bot === bot.id && (h.state === "open" || h.state === "later")).map((h): Decision => ({
        // The node's times are told by its clock.
        ...base, id: `${x.id}|${h.id}`, kind: h.kind, ask: askOf(h), at_ms: h.at_ms - node.skew, due: h.due === null ? null : h.due - node.skew, state: lost ? "lost" : h.state === "later" ? "later" : "now", hold: h,
      })),
      ...(writes ? [{ ...base, id: `${x.id}|writes`, kind: "writes" as const, ask: w.unsettled(writes), n: writes }] : []),
      ...bot.asks.map((a): Decision => ({ ...base, id: `${x.id}|rights:${a.version}`, kind: "rights", ask: a.wants.join(", ") })),
      ...(bot.chat?.asks ? [{ ...base, id: `${x.id}|chat`, kind: "chat" as const, ask: w.chatAsks, pane: bot.chat.pane }] : []),
    ];
  });
}

/** Pure. How urgent: what is overdue or due within a day, then what holds up work, then rights and chats. */
const urgency = (d: Decision, now: number) => (d.due !== null && d.due - now < SOON ? 0 : d.kind === "rights" || d.kind === "chat" ? 2 : 1);

/** Pure. The most urgent first, by their due time or by how long they wait; what cannot be answered now is apart. */
export function sorted(all: Decision[], now: number): Record<Decision["state"], Decision[]> {
  const by = [...all].sort((a, b) => urgency(a, now) - urgency(b, now)
    || (urgency(a, now) === 0 ? a.due! - b.due! : 0)
    || (a.at_ms ?? Infinity) - (b.at_ms ?? Infinity) || a.id.localeCompare(b.id));
  const of = (s: Decision["state"]) => by.filter((d) => d.state === s);
  return { now: of("now"), later: of("later"), lost: of("lost") };
}

/** Pure. How many wait for the user now. */
export const waiting = (all: Decision[]) => all.reduce((n, d) => n + (d.state === "now" ? d.n : 0), 0);

export interface Alarm { kind: "failed" | "input"; count: number; text: string }
/** Pure. The strip's note (#74): how many bots are active; what failed and what waits for the user, each with its number. */
export function noteOf(nodes: ConstructNode[]): { count: number; alarms: Alarm[] } {
  const all = grouped(nodes);
  const n = (id: string) => all.find((g) => g.id === id)?.items.length ?? 0;
  const failed = n("failed"), asking = waiting(decisionsOf(nodes));
  return { count: n("active"), alarms: [
    ...(failed ? [{ kind: "failed" as const, count: failed, text: wording.constructs.nFailed(failed) }] : []),
    ...(asking ? [{ kind: "input" as const, count: asking, text: wording.constructs.nAsking(asking) }] : []),
  ] };
}

// ---- what waits for someone else ----

export interface External { id: string; x: Placed; what: string }
/** Pure. Bots whose work waits for others: shown apart, there is nothing to answer. */
export const waitingFor = (nodes: ConstructNode[]): External[] => placed(nodes).filter((x) => x.node.error === null).flatMap((x) => {
  const n = x.bot.queue?.waiting ?? 0;
  const what = x.bot.waiting ?? (n ? wording.constructs.waitingTasks(n) : null);
  return what && x.bot.state === "active" ? [{ id: x.id, x, what }] : [];
});

// ---- answering ----

export type LaterChoice = "hour" | "morning" | "monday" | "open";
/** Pure. When a question put off is asked again, by this computer's clock; `null`: no time. */
export function laterAt(c: LaterChoice, now: number): number | null {
  if (c === "open") return null;
  if (c === "hour") return now + 3_600_000;
  const d = new Date(now);
  d.setDate(d.getDate() + (c === "morning" ? 1 : (8 - d.getDay()) % 7 || 7));
  return d.setHours(9, 0, 0, 0);
}

/** Pure. What stands between the opened question and an answer. `seen`: as it was when the user opened it; `now`: the same in the list, if it is still there. */
export type Block = "lost" | "gone" | "changed";
export function blockOf(seen: Decision, nodes: ConstructNode[]): Block | null {
  const node = nodes.find((n) => n.id === seen.node);
  const bot = node?.bots.find((b) => b.id === seen.botId);
  if (!node || !bot) return node && node.error !== null ? "lost" : "gone";
  if (node.error !== null) return "lost";
  const now = node.holds.find((h) => h.bot === seen.botId && h.id === seen.hold?.id);
  if (!now || (now.state !== "open" && now.state !== "later")) return "gone";
  return now.seq !== seen.hold!.seq || bot.version !== seen.version ? "changed" : null;
}

/** An answered question stays in the list for a moment, so that one another Deck answered does not just vanish under the hand. */
export interface Settled { d: Decision; /** `null`: its node has not said yet. */ state: HoldState | null; mine: boolean; at: number }
export const SETTLED_MS = 60_000;

/**
 * Pure. The answered ones after a new list. A hold that is no longer there although its node answers was answered or
 * taken back; `mine`: ids this Deck answered.
 */
export function settle(had: Settled[], before: Decision[], nodes: ConstructNode[], mine: ReadonlySet<string>, now: number): Settled[] {
  const open = new Set(decisionsOf(nodes).map((d) => d.id));
  const gone = before.filter((d) => d.hold && d.state !== "lost" && !open.has(d.id) && !had.some((s) => s.d.id === d.id) && nodes.some((n) => n.id === d.node && n.error === null && n.bots.some((b) => b.id === d.botId)));
  const kept = had.filter((s) => now - s.at < SETTLED_MS && !open.has(s.d.id));
  return gone.length || kept.length !== had.length ? [...kept, ...gone.map((d) => ({ d, state: null, mine: mine.has(d.id), at: now }))] : had;
}

// ---- telling ----

/**
 * Pure. What to tell the user of a new list, once each. `told`: the ids known so far, by node; a node heard for the first
 * time says nothing (as a chat seen for the first time, `transitions`), one without contact changes nothing. A chat's
 * question is told by the chat itself.
 */
export function news(told: ReadonlyMap<string, ReadonlySet<string>>, nodes: ConstructNode[]): { told: Map<string, Set<string>>; fresh: Decision[] } {
  const next = new Map<string, Set<string>>(), fresh: Decision[] = [];
  const all = decisionsOf(nodes).filter((d) => d.kind !== "chat" && d.state === "now");
  for (const n of nodes) {
    const had = told.get(n.id);
    if (n.error !== null || n.at === null || n.old) { if (had) next.set(n.id, new Set(had)); continue; }
    const mine = all.filter((d) => d.node === n.id);
    if (had) fresh.push(...mine.filter((d) => !had.has(d.id)));
    next.set(n.id, new Set(mine.map((d) => d.id)));
  }
  return { told: next, fresh };
}
