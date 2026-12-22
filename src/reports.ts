/**
 * Worker reports in an orchestrator's chat (ADR 0012): what deck-server says
 * about the run behind each report (`deck.agent.reports`, by event id), what
 * can be done with it, and the answer the user is writing to one. Which run
 * an answer goes to is never worked out here from a title, a text or the
 * open tab: Deck names the event, the server knows its session. Pure;
 * ChatView keeps the state and makes the calls.
 */
import type { ChatItem, WorkerNote } from "./transcript";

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
  type: WorkerNote["what"];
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
 * An answer being written: the report it answers and the words it quotes.
 * Bound to the event, so neither a rename nor another run of the same title
 * changes where it goes; the title shown is looked up while it is shown.
 */
export interface ReplyDraft {
  event: string;
  quote: string;
  /** The quoted words are the owner's own message about the report, not the report itself: sent along. */
  own: boolean;
  /** Why the last try was not delivered. */
  error?: string;
  /** The last try: the same answer sent again carries its id, so the server never delivers it twice. */
  tried?: { id: string; body: string };
}

/** The id to send `body` with: the last try's own for the same answer, else a new one. */
export function attemptOf(d: ReplyDraft, body: string, fresh: () => string): { id: string; body: string } {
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
export function afterReply(all: ReplyDrafts, pane: string, sent: ReplyDraft, error?: string): ReplyDrafts {
  const now = all[pane];
  if (!now || now.event !== sent.event || now.quote !== sent.quote) return all;
  return withReply(all, pane, error === undefined ? null : { ...now, tried: sent.tried, error });
}

/** The words after the server's error code: `the server refused deck.agent.reply: …`. */
export const reasonOf = (e: unknown): string => String(e).replace(/^Error: /, "").replace(/^the server refused deck\.[\w.]+: /, "");

/** One line of a quote for the bar above the input. */
export const quoteLine = (text: string): string => text.replace(/[*_`#>]+/g, "").replace(/\s+/g, " ").trim().slice(0, 300);
