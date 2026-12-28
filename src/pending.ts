/**
 * Messages the user sent that the transcript does not show yet. Deck shows
 * each at once, dimmed, with where it is: on its way to the server, waiting
 * in the session's queue while the agent works, taken by the agent, or not
 * delivered; `unsure`: the link broke before the answer, only the chat shows
 * whether it arrived. It goes away when the transcript has it (then the real message
 * stands in its place). Pure but for the book, which holds the list of every pane.
 */
import { createSignal } from "solid-js";
import type { ChatItem } from "./transcript";
import { withAttachments } from "./attach";
import { canBe, hasMarks } from "./elided";

export type PendingState = "sending" | "queued" | "taken" | "failed" | "unsure";

export interface Pending {
  id: string;
  /** The text as the user wrote it (without the attachment list). */
  text: string;
  images: string[];
  files: string[];
  /** When it was sent (ms). */
  at: number;
  state: PendingState;
  error?: string;
  /** The uploaded files behind `files`. */
  attached?: SentFile[];
  /** Turns of the user that were there when it was sent, or are another message's: none of them is this one. */
  seen?: string[];
  /** It stands in place of an earlier message: which one, where the conversation goes back to, and the words before the user's own. */
  edit?: { key: string; at: string | null; head?: string };
}
export interface SentFile { id: string; name: string; size: number; sent: number; path?: string; error?: string }

type Written = Pick<Pending, "text" | "images" | "attached">;
/** Pure. The words that are sent for it. */
const wordsOf = (m: Written): string => withAttachments(m.text, (m.attached ?? []).flatMap((a) => (a.path ? [a.path] : [])));

/** Pure. A message as the server takes it. */
export function bodyOf(m: Written): { text: string; images: { media_type: string; data: string }[] } {
  const images = m.images.map((src) => /^data:([^;,]+);base64,(.*)$/s.exec(src)).filter((x): x is RegExpExecArray => !!x).map((x) => ({ media_type: x[1], data: x[2] }));
  return { text: wordsOf(m), images };
}
/** Pure. How it is sent, the first time or again: an edit stays one, and nothing of it is left behind. */
export function requestOf(m: Pending): { method: "send" | "rewind"; params: Record<string, unknown> } {
  const { text, images } = bodyOf(m);
  return m.edit ? { method: "rewind", params: { text: (m.edit.head ?? "") + text, images, at: m.edit.at ?? "" } } : { method: "send", params: { text, images } };
}

/** The transcript's clock may be a little behind. */
const EARLY_MS = 5_000;
const early = (ts: number, m: Pick<Pending, "at">) => !!ts && ts < m.at - EARLY_MS;
/** Pure. The turns that are there at `at` and could be taken for a message sent then. */
export const seenAt = (items: ChatItem[], at: number): string[] => items.flatMap((it) => (it.kind === "user" && !early(it.ts, { at }) ? [it.key] : []));

const norm = (s: string) => s.replace(/\s+/g, " ").trim();

/** A transcript turn of the user that is this message (sent no earlier than a little before it). */
export function shows(it: ChatItem, m: Pending): boolean {
  if (it.kind !== "user") return false;
  if (early(it.ts, m) || (m.edit && it.key === m.edit.key) || m.seen?.includes(it.key)) return false;
  // (A text left out has its file list, and what stood before an answer to a report, in it.)
  if (hasMarks(it.text)) return [...new Set([m.text, wordsOf(m), (m.edit?.head ?? "") + wordsOf(m)])].some((t) => canBe(it.text, t));
  const a = norm(it.text), b = norm(m.text);
  if (!b) return it.images.length === m.images.length && it.files.length === m.files.length;
  return a === b || a.includes(b);
}

/**
 * The list without what the transcript now shows. A message counts as shown
 * once a user turn that was not there before it carries its text. That turn is
 * then nobody else's: the same text sent twice waits for its own copy, however
 * many times the transcript is looked at.
 */
export function settle(list: Pending[], items: ChatItem[]): Pending[] {
  if (!list.length) return list;
  const used = new Set<string>();
  const out = list.filter((m) => {
    for (let i = items.length - 1; i >= 0; i--) {
      const it = items[i];
      if (it.kind !== "user") continue;
      if (early(it.ts, m)) break;
      if (!used.has(it.key) && shows(it, m)) { used.add(it.key); return false; }
    }
    return true;
  });
  return used.size ? out.map((m) => ({ ...m, seen: [...(m.seen ?? []), ...used] })) : list;
}

/** The lists of all panes, for as long as the window lives: what becomes of a message reaches its chat whether or not that is on screen, or was opened anew. */
export function createPendings() {
  const [all, setAll] = createSignal<Readonly<Record<string, Pending[]>>>({});
  const NONE: Pending[] = [];
  const of = (pane: string): Pending[] => all()[pane] ?? NONE;
  const change = (pane: string, f: (l: Pending[]) => Pending[]) => setAll((m) => {
    const had = m[pane] ?? NONE, next = f(had);
    if (next === had) return m;
    const { [pane]: _, ...rest } = m;
    return next.length ? { ...rest, [pane]: next } : rest;
  });
  return { of, change };
}

/** The agent echoed a user message (it took it): mark the oldest waiting copy of that text. */
export function taken(list: Pending[], text: string): Pending[] {
  const t = norm(text);
  const i = list.findIndex((m) => (m.state === "queued" || m.state === "sending" || m.state === "unsure") && t.includes(norm(m.text)));
  if (i < 0) return list;
  const out = [...list];
  out[i] = { ...out[i], state: "taken" };
  return out;
}

/** Nobody knows whether it was delivered; what the chat already said of it stands. */
export const unsure = (list: Pending[], id: string): Pending[] => list.map((m) => (m.id === id && m.state === "sending" ? { ...m, state: "unsure" } : m));

export function setState(list: Pending[], id: string, state: PendingState, error?: string): Pending[] {
  return list.map((m) => (m.id === id ? { ...m, state, error } : m));
}
