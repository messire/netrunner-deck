/**
 * Messages the user sent that the transcript does not show yet. Deck shows
 * each at once, dimmed, with where it is: on its way to the server, waiting
 * in the session's queue while the agent works, taken by the agent, or not
 * delivered; `unsure`: the link broke before the answer, only the chat shows
 * whether it arrived. It goes away when the transcript has it (then the real message
 * stands in its place).
 *
 * Each is sent with a uuid of its own, which `claude` says again when it takes
 * the message and writes into the transcript: by that it is known for certain.
 * A server or host of before gives it another; then its whole text counts, and
 * nothing less. One that was handed over and of which nothing is heard, though
 * the agent is at rest, is `unsure` too: with the `claude` or the server it was
 * given to it may be gone (`createPatience`).
 *
 * Pure but for the book, which holds the list of every pane.
 */
import { createSignal } from "solid-js";
import { userText, type ChatItem } from "./transcript";
import type { Echo } from "./agent";
import { withAttachments } from "./attach";
import { canBe, hasMarks } from "./elided";

export type PendingState = "sending" | "queued" | "taken" | "failed" | "unsure";

export interface Pending {
  id: string;
  /** What `claude` knows it by. */
  uuid?: string;
  /** The text as the user wrote it (without the attachment list). */
  text: string;
  images: string[];
  files: string[];
  /** When it was sent (ms). */
  at: number;
  state: PendingState;
  error?: string;
  /** Who has it since the server took it. */
  given?: Holder;
  /** `unsure` because nothing was heard of it, not because a link broke. */
  silent?: true;
  /** The uploaded files behind `files`. */
  attached?: SentFile[];
  /** Turns of the user that were there when it was sent, or are another message's: none of them is this one. */
  seen?: string[];
  /** It stands in place of an earlier message: which one, where the conversation goes back to, and the words before the user's own. */
  edit?: { key: string; at: string | null; head?: string };
}
/** The server process and the host (its epoch) of a chat, as far as they are known. */
export interface Holder { server?: string; host?: string }
export interface SentFile { id: string; name: string; size: number; sent: number; path?: string; error?: string }

/** (`crypto.randomUUID` is not there on every page a webview shows.) */
export function newUuid(): string {
  const b = crypto.getRandomValues(new Uint8Array(16));
  b[6] = (b[6] & 0x0f) | 0x40; b[8] = (b[8] & 0x3f) | 0x80;
  const hex = [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
  return hex.replace(/^(.{8})(.{4})(.{4})(.{4})/, "$1-$2-$3-$4-");
}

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
  const { text, images } = bodyOf(m), uuid = m.uuid ? { uuid: m.uuid } : {};
  return m.edit ? { method: "rewind", params: { text: (m.edit.head ?? "") + text, images, at: m.edit.at ?? "", ...uuid } } : { method: "send", params: { text, images, ...uuid } };
}
/**
 * Pure. The message on its way, the first time or again. It keeps its uuid:
 * `claude` takes none twice, so one that did arrive is not said twice. An edit
 * gets a new one, as the conversation is cut back for it each time.
 */
export const sending = (m: Pending, uuid = newUuid): Pending =>
  ({ ...m, uuid: (!m.edit && m.uuid) || uuid(), state: "sending", error: undefined, given: undefined, silent: undefined });

/** The transcript's clock may be a little behind. */
const EARLY_MS = 5_000;
const early = (ts: number, m: Pick<Pending, "at">) => !!ts && ts < m.at - EARLY_MS;
/** Pure. The turns that are there at `at` and could be taken for a message sent then. */
export const seenAt = (items: ChatItem[], at: number): string[] => items.flatMap((it) => (it.kind === "user" && !early(it.ts, { at }) ? [it.key] : []));

const norm = (s: string) => s.replace(/\s+/g, " ").trim();
/** Line by line, so that a message can be told from words inside another's line. */
const lined = (s: string) => s.split("\n").map(norm).filter(Boolean).join("\n");

/** All that is sent for it may read like. */
const texts = (m: Pending) => [...new Set([m.text, wordsOf(m), (m.edit?.head ?? "") + m.text, (m.edit?.head ?? "") + wordsOf(m)])];
type User = Extract<ChatItem, { kind: "user" }>;
const isNamed = (it: User, m: Pending) => !!m.uuid && (it.key === m.uuid || it.sent === m.uuid);
/** It was there before, or is another message's. */
const isOther = (it: User, m: Pending) => early(it.ts, m) || (m.edit && it.key === m.edit.key) || !!m.seen?.includes(it.key);

/** A transcript turn of the user that is this message: by its uuid, else by its whole text (sent no earlier than a little before it). */
export function shows(it: ChatItem, m: Pending): boolean {
  if (it.kind !== "user") return false;
  if (isNamed(it, m)) return true;
  if (isOther(it, m)) return false;
  // (A text left out has its file list, and what stood before an answer to a report, in it.)
  if (hasMarks(it.text)) return texts(m).some((t) => canBe(it.text, t));
  const a = norm(it.text);
  if (!norm(m.text) && (a || it.images.length !== m.images.length || it.files.length !== m.files.length)) return false;
  return texts(m).some((t) => a === norm(t));
}

/** Messages that follow each other in `list` and together are `text`: `claude` takes those that waited as one. */
function together(list: Pending[], text: string): Pending[] {
  const all = lined(text);
  for (let i = 0; i < list.length; i++) {
    let sum = "";
    for (let j = i; j < list.length; j++) {
      const t = lined(wordsOf(list[j]));
      if (!t) break;
      sum = sum ? `${sum}\n${t}` : t;
      if (sum === all) return list.slice(i, j + 1);
      if (!all.startsWith(`${sum}\n`)) break;
    }
  }
  return [];
}

/**
 * The list without what the transcript now shows; `has`: it has the message of
 * this uuid, shown or not. A turn that is one message's is then nobody else's:
 * the same text sent twice waits for its own copy, however many times the
 * transcript is looked at.
 */
export function settle(list: Pending[], items: ChatItem[], has: (uuid: string) => boolean = () => false): Pending[] {
  if (!list.length) return list;
  const users = items.filter((it): it is User => it.kind === "user").reverse();
  const used = new Set<string>(), there = new Set<Pending>();
  const is = (it: User, m: Pending) => { used.add(it.key); there.add(m); };
  // Those that are certain first: none of theirs is taken for another's.
  for (const m of list) {
    const it = users.find((u) => isNamed(u, m));
    if (it) is(it, m); else if (m.uuid && has(m.uuid)) there.add(m);
  }
  for (const m of list) {
    const it = there.has(m) ? undefined : users.find((u) => !used.has(u.key) && shows(u, m));
    if (it) is(it, m);
  }
  for (const it of users) {
    if (used.has(it.key) || hasMarks(it.text)) continue;
    const left = list.filter((m) => !there.has(m) && !isOther(it, m));
    for (const m of together(left, it.text)) is(it, m);
    // `claude` took it, so where its lines stand is where it went.
    const lines = `\n${lined(it.text)}\n`;
    for (const m of left) if (m.state === "taken" && lined(m.text) && lines.includes(`\n${lined(m.text)}\n`)) is(it, m);
  }
  if (!there.size) return list;
  return list.filter((m) => !there.has(m)).map((m) => (used.size ? { ...m, seen: [...(m.seen ?? []), ...used] } : m));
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

/** The agent said a user message again (it took it): the one of that uuid, else the oldest waiting copy of that text. */
export function taken(list: Pending[], echo: Echo): Pending[] {
  const mark = (these: Pending[]) => (these.length ? list.map((m) => (these.includes(m) ? { ...m, state: "taken" as const, error: undefined, silent: undefined } : m)) : list);
  const named = echo.uuid ? list.find((m) => m.uuid === echo.uuid) : undefined;
  if (named) return named.state === "taken" ? list : mark([named]);
  const waits = list.filter((m) => (m.state === "queued" || m.state === "sending" || m.state === "unsure") && !m.seen?.includes(echo.uuid));
  const said = [echo.text, userText(echo.text)].map(norm);
  const same = waits.find((m) => texts(m).some((t) => said.includes(norm(t))));
  return mark(same ? [same] : together(waits, echo.text));
}

/** So long the agent is at rest and says nothing of a message: that may be lost with whoever had it ... */
export const REPLACED_MS = 30_000;
/** ... or, when that one is still there, is not going to be taken. (The host waits no longer for one that `claude` began with.) */
export const SILENT_MS = 120_000;

/**
 * Counts how long nothing is heard of the messages that were handed over.
 * `look`: `ms` more have passed, all of it with the agent at rest and the
 * transcript read; `reset` when that is no longer so. It never says that a
 * message is lost, only that nobody confirms it.
 */
export function createPatience() {
  const waited = new Map<string, number>();
  return {
    reset: () => waited.clear(),
    look(list: Pending[], now: Holder, ms: number): Pending[] {
      const other = (a?: string, b?: string) => !!a && !!b && a !== b;
      const over = new Set<string>();
      for (const m of list) {
        if (m.state !== "queued") { waited.delete(m.id); continue; }
        const sum = (waited.get(m.id) ?? 0) + ms;
        waited.set(m.id, sum);
        const replaced = other(m.given?.server, now.server) || other(m.given?.host, now.host);
        if (sum >= (replaced ? REPLACED_MS : SILENT_MS)) { over.add(m.id); waited.delete(m.id); }
      }
      return over.size ? list.map((m) => (over.has(m.id) ? { ...m, state: "unsure", silent: true } : m)) : list;
    },
  };
}

/** Nobody knows whether it was delivered; what the chat already said of it stands. */
export const unsure = (list: Pending[], id: string): Pending[] => list.map((m) => (m.id === id && m.state === "sending" ? { ...m, state: "unsure" } : m));

export function setState(list: Pending[], id: string, state: PendingState, error?: string): Pending[] {
  return list.map((m) => (m.id === id ? { ...m, state, error } : m));
}
