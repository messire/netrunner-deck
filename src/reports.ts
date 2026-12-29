/**
 * Worker reports in an orchestrator's chat (ADR 0012): what deck-server says
 * about the run behind each report (`deck.agent.reports`, by event id), what
 * can be done with it, and the answer the user is writing to one. Which run
 * an answer goes to is never worked out here from a title, a text or the
 * open tab: Deck names the event, the server knows its session. Pure;
 * ChatView keeps the state and makes the calls.
 */
import type { Tree } from "./api";
import type { ChatItem, WorkerNote, ReplyHead } from "./transcript";

/** `offline`: the run is there but does not answer now (its host is starting, its link is down). */
export type RunLife = "open" | "closed" | "offline";
export interface GivenReply { text: string; quote: string; at: number }
export interface Report {
  /** The run's Claude session id: the same after a restore. */
  run: string;
  title: string;
  state: RunLife;
  /** Its conversation is still on that machine. */
  restorable: boolean;
  pane_id?: string | null;
  status?: string | null;
  turn: number;
  /** `handed`: no report, but work this chat gave the run; its words are the owner's own message. */
  type: WorkerNote["what"] | "handed";
  /** The run's own last words in that turn, when it had any. */
  text?: string | null;
  at: number;
  /** What the user answered to it. */
  replies?: GivenReply[];
}
export type Reports = Readonly<Record<string, Report>>;

/** Event ids asked about at once: the newest. */
const MAX_EVENTS = 500;
export function eventsOf(items: readonly ChatItem[]): string[] {
  const ids = new Set<string>();
  for (const it of items) if (it.kind === "report") ids.add(it.note.event);
  return [...ids].slice(-MAX_EVENTS);
}

/**
 * Which of the owner's messages tells that a run was given work, by item key:
 * the first one shown after it in that turn of the user's (`left`: not shown).
 * The server says what was handed on and when; the transcript is written on
 * the same machine, by the same clock. A run given work twice counts once.
 */
export function handedIn(items: readonly ChatItem[], reports: Reports, left: ReadonlySet<string> = new Set()): Map<string, string[]> {
  const under = new Map<string, string[]>();
  const all = Object.entries(reports).filter(([, r]) => r.type === "handed").sort(([, a], [, b]) => a.at - b.at);
  for (const [event, r] of all) {
    // Older than what is loaded of the chat.
    if (!items.length || r.at < items[0].ts) continue;
    let from = items.length - 1;
    while (from > 0 && !(items[from].kind === "user" && items[from].ts <= r.at)) from--;
    const end = items.findIndex((it, i) => i > from && it.kind === "user");
    const told = items.slice(from, end < 0 ? undefined : end)
      .find((it) => it.kind === "assistant" && !it.summary && !it.after && it.ts >= r.at && !left.has(it.key));
    if (!told) continue;
    under.set(told.key, [...(under.get(told.key) ?? []).filter((e) => reports[e].run !== r.run), event]);
  }
  return under;
}

/** An answer to a report as it stands in the owner's chat. */
export interface ShownReply extends GivenReply { key: string; event: string }

/**
 * Where the user's answers to reports stand in the owner's chat: at their
 * time, under the last item from before them (by its key), like every other
 * message of theirs. The owner's own transcript does not have them: they went
 * to the runs. `known` keeps the objects of the last call, so an answer that
 * is shown already is not drawn anew.
 */
export function repliesUnder(items: readonly ChatItem[], reports: Reports, known: Map<string, ShownReply> = new Map()): Map<string, ShownReply[]> {
  const all = Object.entries(reports).flatMap(([event, r]) => (r.replies ?? []).map((g, i) => {
    const key = `${event}#${i}`;
    const reply = known.get(key) ?? { ...g, key, event };
    known.set(key, reply);
    return reply;
  })).sort((a, b) => a.at - b.at);
  const under = new Map<string, ShownReply[]>();
  for (const r of all) {
    const to = reports[r.event];
    const own = to.type !== "handed" ? items.findIndex((it) => it.kind === "report" && it.note.event === r.event)
      : items.length && items[0].ts <= r.at ? items.findIndex((it) => it.ts >= to.at) : -1;
    if (own < 0) continue;
    // Never over the report it answers, whatever the clocks say.
    let i = items.length - 1;
    while (i > own && items[i].ts > r.at) i--;
    under.set(items[i].key, [...(under.get(items[i].key) ?? []), r]);
  }
  return under;
}

/** What the row under a message offers. Nothing without a known run. */
export function actionsOf(r: Report | undefined): { reply: boolean; open: boolean; close: boolean; restore: boolean } {
  return {
    reply: r?.state === "open",
    open: !!r && r.state !== "closed" && !!r.pane_id,
    close: r?.state === "open",
    restore: r?.state === "closed" && r.restorable,
  };
}

/**
 * The runs of `owner`'s reports as the tree has them. Another value: one was closed (from its
 * own tab too), restored, renamed or restarted, and the server is asked about them again.
 */
export function runsSeen(tree: Pick<Tree, "roles" | "panes" | "tabs">, owner: string, reports: Reports): string {
  const runs = new Set([...(tree.roles ?? []).filter((r) => r.started_by === owner).map((r) => r.pane_id), ...Object.values(reports).map((r) => r.pane_id)]);
  const panes = tree.panes.filter((x) => runs.has(x.pane_id));
  const tabs = new Set(panes.map((x) => x.tab_id));
  return JSON.stringify([panes.map((x) => [x.pane_id, x.label, x.agent_session?.value]), tree.tabs.filter((x) => tabs.has(x.tab_id)).map((x) => x.label)]);
}

export type RunDoing = "closing" | "restoring";
/** By run: what was tried with it and why that failed. */
export type RunFailures = Readonly<Record<string, { doing: RunDoing; why: string }>>;
/**
 * The failures that still hold after the server was asked again. With the link down only the
 * answer may have been lost: a run that is closed (or open) after all has nothing to explain.
 */
export function stillFailed(failed: RunFailures, reports: Reports): RunFailures {
  const state = new Map(Object.values(reports).map((r) => [r.run, r.state]));
  const left = Object.entries(failed).filter(([run, f]) => state.get(run) !== (f.doing === "closing" ? "closed" : "open"));
  return left.length === Object.keys(failed).length ? failed : Object.fromEntries(left);
}

/**
 * An answer being written: the report it answers and the words it quotes.
 * Bound to the event, so neither a rename nor another run of the same title
 * changes where it goes; the title shown is looked up while it is shown.
 */
export interface ReportReply {
  event: string;
  quote: string;
  /** The quoted words are the owner's own message about the report, not the report itself: sent along. */
  own: boolean;
  /** Why the last try was not delivered. */
  error?: string;
  /** The last try: the same answer sent again carries its id, so the server never delivers it twice. */
  tried?: { id: string; body: string };
}

/**
 * An answer to a message of the chat itself: an ordinary message to the same
 * session, with the quote before it. The quote is taken at the click, so
 * nothing that is loaded or said later changes it; `session` is where it goes
 * and nowhere else.
 */
export interface LocalReply {
  /** The message (`messageId`), to mark it in the chat. */
  message: string;
  session: string;
  by: "user" | "assistant";
  /** When it was written (ms; 0: not known). */
  at: number;
  quote: string;
  /** Part of the message is not loaded yet (src/elided.ts): `quote` is only how it begins, and is not sent. */
  raw?: string;
  error?: string;
}
export type ReplyDraft = ReportReply | LocalReply;
export const isLocal = (d: ReplyDraft | undefined): d is LocalReply => !!d && "message" in d;

/** Words of the user or the agent that can be answered in their own chat. */
export const quotable = (it: ChatItem): it is Extract<ChatItem, { kind: "user" | "assistant" }> =>
  (it.kind === "user" || (it.kind === "assistant" && !it.summary)) && !!it.text.trim() && !it.text.startsWith("[Request interrupted by user");
/** (The parts of one message around its tool calls have one key.) */
export const messageId = (it: ChatItem): string => `${it.key}@${it.ts}`;

/** What stands before the user's words in such an answer; `replyOf` (src/transcript.ts) reads it back. */
export function quoteHead(d: Pick<LocalReply, "by" | "at" | "quote">): string {
  const which = d.by === "assistant" ? "The user answers this earlier message of yours" : "The user refers to this earlier message of their own";
  const lines = d.quote.replace(/\r\n?/g, "\n").split("\n").map((l) => `> ${l}`).join("\n");
  return `[deck:reply-to message by=${d.by}${d.at ? ` at=${new Date(d.at).toISOString()}` : ""}] ${which} in this conversation, quoted in full. The user's new message follows the quote:\n${lines}\n\n`;
}
export const headOfReply = (d: LocalReply): ReplyHead => ({ head: quoteHead(d), quote: d.quote, by: d.by, ...(d.at ? { at: d.at } : {}) });

/** The id to send `body` with: the last try's own for the same answer, else a new one. */
export function attemptOf(d: ReportReply, body: string, fresh: () => string): { id: string; body: string } {
  return d.tried?.body === body ? d.tried : { id: fresh(), body };
}

/** Per chat: what is being answered there. A chat without an entry sends to its own run. */
export type ReplyDrafts = Readonly<Record<string, ReplyDraft>>;
export function withReply(all: ReplyDrafts, pane: string, d: ReplyDraft | null): ReplyDrafts {
  const { [pane]: _, ...rest } = all;
  return d ? { ...rest, [pane]: d } : rest;
}

/**
 * After a try: delivered, the chat sends to its own run again; not delivered,
 * the answer stays bound with the reason. `sent` is what was tried: an
 * answer to another report started meanwhile is left alone.
 */
export function afterReply(all: ReplyDrafts, pane: string, sent: ReportReply, error?: string): ReplyDrafts {
  const now = all[pane];
  if (!now || isLocal(now) || now.event !== sent.event || now.quote !== sent.quote) return all;
  return withReply(all, pane, error === undefined ? null : { ...now, tried: sent.tried, error });
}

/** The words after the server's error code: `the server refused deck.agent.reply: …`. */
export const reasonOf = (e: unknown): string => String(e).replace(/^Error: /, "").replace(/^the server refused deck\.[\w.]+: /, "");

/** One line of a quote for the bar above the input. */
export const quoteLine = (text: string): string => text.replace(/[*_`#>]+/g, "").replace(/\s+/g, " ").trim().slice(0, 300);
