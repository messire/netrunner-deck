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
 * nothing less. What becomes of one that was handed over and of which nothing
 * is heard, `src/confirm.ts` asks the node.
 *
 * Pure but for the book, which holds the list of every pane.
 */
import { createSignal } from "solid-js";
import { userText, type ChatItem, type ReplyHead } from "./transcript";
import { quoteHead, type LocalReply } from "./reports";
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
  /** Its node cannot say what became of it: it may stand in the chat. */
  hint?: true;
  /** `claude` is done with its uuid and would take none like it again. */
  spent?: true;
  /** The uploaded files behind `files`. */
  attached?: SentFile[];
  /** Turns of the user that were there when it was sent, or are another message's: none of them is this one. */
  seen?: string[];
  /** It stands in place of an earlier message: which one, where the conversation goes back to, and what that one answered. */
  edit?: { key: string; at: string | null; reply?: ReplyHead };
  /** The message of the chat it answers. */
  reply?: LocalReply;
  /** The session it was written for, when it answers or replaces something there: it goes to no other. */
  session?: string;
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

/** Pure. The words before the user's own. (Read back from a message without words, a quote has no end of its own.) */
const quoteOf = (m: Pick<Pending, "edit" | "reply">): string => (m.edit ? m.edit.reply ? `${m.edit.reply.head.trimEnd()}\n\n` : "" : m.reply ? quoteHead(m.reply) : "");

/** Pure. A message as the server takes it. */
export function bodyOf(m: Written): { text: string; images: { media_type: string; data: string }[] } {
  const images = m.images.map((src) => /^data:([^;,]+);base64,(.*)$/s.exec(src)).filter((x): x is RegExpExecArray => !!x).map((x) => ({ media_type: x[1], data: x[2] }));
  return { text: wordsOf(m), images };
}
/** Pure. How it is sent, the first time or again: an edit stays one, and nothing of it is left behind. */
export function requestOf(m: Pending): { method: "send" | "rewind"; params: Record<string, unknown> } {
  const { text: words, images } = bodyOf(m), uuid = m.uuid ? { uuid: m.uuid } : {}, text = quoteOf(m) + words;
  return m.edit ? { method: "rewind", params: { text, images, at: m.edit.at ?? "", ...uuid } } : { method: "send", params: { text, images, ...uuid } };
}
/**
 * Pure. The message on its way, the first time or again. It keeps its uuid:
 * a host or `claude` that knows it does not take it twice (one started since
 * may not know it: then the card has a hint). An edit gets a new one, as the
 * conversation is cut back for it each time, and so does one that `claude` was
 * done with without it: under the old one it would be passed over.
 */
export const sending = (m: Pending, uuid = newUuid): Pending =>
  ({ ...m, uuid: (!m.edit && !m.spent && m.uuid) || uuid(), state: "sending", error: undefined, given: undefined, silent: undefined, hint: undefined, spent: undefined });

/** The transcript's clock may be a little behind. */
const EARLY_MS = 5_000;
const early = (ts: number, m: Pick<Pending, "at">) => !!ts && ts < m.at - EARLY_MS;
/** Pure. The turns that are there at `at` and could be taken for a message sent then. */
export const seenAt = (items: ChatItem[], at: number): string[] => items.flatMap((it) => (it.kind === "user" && !early(it.ts, { at }) ? [it.key] : []));

const norm = (s: string) => s.replace(/\s+/g, " ").trim();
/** Line by line, so that a message can be told from words inside another's line. */
const lined = (s: string) => s.split("\n").map(norm).filter(Boolean).join("\n");

/** All that is sent for it may read like: "Yes" and the answer "Yes" to something are two. */
const texts = (m: Pending) => [...new Set([m.text, wordsOf(m)])].map((t) => quoteOf(m) + t);
type User = Extract<ChatItem, { kind: "user" }>;
const rawOf = (it: User) => (it.reply?.head ?? "") + it.text;
const isNamed = (it: User, m: Pending) => !!m.uuid && (it.key === m.uuid || it.sent === m.uuid);
/** It was there before, or is another message's. */
const isOther = (it: User, m: Pending) => early(it.ts, m) || (m.edit && it.key === m.edit.key) || !!m.seen?.includes(it.key);

/** A transcript turn of the user that is this message: by its uuid, else by its whole text (sent no earlier than a little before it). */
export function shows(it: ChatItem, m: Pending): boolean {
  if (it.kind !== "user") return false;
  if (isNamed(it, m)) return true;
  if (isOther(it, m)) return false;
  // (A text left out has its file list in it, and its quote unless that was read off its beginning.)
  if (hasMarks(it.text)) return it.reply ? norm(it.reply.head) === norm(quoteOf(m)) && [m.text, wordsOf(m)].some((t) => canBe(it.text, t)) : texts(m).some((t) => canBe(it.text, t));
  const a = norm(rawOf(it));
  if (!norm(m.text) && (norm(it.text) || it.images.length !== m.images.length || it.files.length !== m.files.length)) return false;
  return texts(m).some((t) => a === norm(t));
}

/**
 * Whether the words alone may tell that a turn is this message. Not when its
 * host (`names`) has called a message by the uuid Deck gave it: then another
 * client's with the same words is not this one.
 */
const byWords = (m: Pending, names: string) => !names || !m.uuid || (m.given?.host ?? names) !== names;

/** Messages that follow each other in `list` and together are `text`: `claude` takes those that waited as one. */
function together(list: Pending[], text: string): Pending[] {
  const all = lined(text);
  for (let i = 0; i < list.length; i++) {
    let sum = "";
    for (let j = i; j < list.length; j++) {
      const t = lined(quoteOf(list[j]) + wordsOf(list[j]));
      if (!t) break;
      sum = sum ? `${sum}\n${t}` : t;
      if (sum === all) return list.slice(i, j + 1);
      if (!all.startsWith(`${sum}\n`)) break;
    }
  }
  return [];
}

/** Those that `text`, which has `m`, has besides. */
const withIt = (list: Pending[], m: Pending, text: string): Pending[] => { const all = together(list, text); return all.includes(m) ? all : []; };

/**
 * The list without what the transcript now shows; `has`: it has the message of
 * this uuid, shown or not. A turn that is one message's is then nobody else's:
 * the same text sent twice waits for its own copy, however many times the
 * transcript is looked at. `names`: the host that knows messages by uuid.
 */
export function settle(list: Pending[], items: ChatItem[], has: (uuid: string) => boolean = () => false, names = ""): Pending[] {
  if (!list.length) return list;
  const users = items.filter((it): it is User => it.kind === "user").reverse();
  const used = new Set<string>(), there = new Set<Pending>();
  const is = (it: User, m: Pending) => { used.add(it.key); there.add(m); };
  // Those that are certain first: none of theirs is taken for another's.
  for (const m of list) {
    const it = users.find((u) => isNamed(u, m));
    // (It may have gone in together with others, under the uuid of one of them.)
    if (it) for (const x of hasMarks(it.text) ? [m] : [m, ...withIt(list, m, rawOf(it))]) is(it, x); else if (m.uuid && has(m.uuid)) there.add(m);
  }
  for (const m of list) {
    // (One that `claude` took is there, whatever its line is called.)
    const it = there.has(m) || !(byWords(m, names) || m.state === "taken") ? undefined : users.find((u) => !used.has(u.key) && shows(u, m));
    if (it) is(it, m);
  }
  for (const it of users) {
    if (used.has(it.key) || hasMarks(it.text)) continue;
    const left = list.filter((m) => !there.has(m) && !isOther(it, m));
    const all = together(left, rawOf(it));
    if (all.length > 1 || all.every((m) => byWords(m, names))) for (const m of all) is(it, m);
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
  const named = new Map<string, string>();
  const of = (pane: string): Pending[] => all()[pane] ?? NONE;
  const change = (pane: string, f: (l: Pending[]) => Pending[]) => setAll((m) => {
    const had = m[pane] ?? NONE, next = f(had);
    if (next === had) return m;
    const { [pane]: _, ...rest } = m;
    return next.length ? { ...rest, [pane]: next } : rest;
  });
  return {
    of, change,
    /** The host of `pane` that calls messages by the uuid Deck gave them, "" when none did. */
    names: (pane: string) => named.get(pane) ?? "",
    named: (pane: string, host: string) => { named.set(pane, host); },
  };
}

/** The agent said a user message again (it took it): the one of that uuid, else the oldest waiting copy of that text (`names`: as in `settle`). */
export function taken(list: Pending[], echo: Echo, names = ""): Pending[] {
  const mark = (these: Pending[]) => (these.length ? list.map((m) => (these.includes(m) ? { ...m, state: "taken" as const, error: undefined, silent: undefined, hint: undefined, spent: undefined } : m)) : list);
  const named = echo.uuid ? list.find((m) => m.uuid === echo.uuid) : undefined;
  if (named) {
    const all = [named, ...withIt(list, named, echo.text)].filter((m) => m.state !== "taken");
    return mark(all);
  }
  const waits = list.filter((m) => (m.state === "queued" || m.state === "sending" || m.state === "unsure") && !m.seen?.includes(echo.uuid));
  // (Of what Claude Code itself puts there no words are left, which is not a message without words.)
  const said = [echo.text, userText(echo.text) || echo.text].map(norm);
  const same = waits.find((m) => byWords(m, names) && texts(m).some((t) => said.includes(norm(t))));
  if (same) return mark([same]);
  const all = together(waits, echo.text);
  return mark(all.length > 1 || all.every((m) => byWords(m, names)) ? all : []);
}

/** Nobody knows whether it was delivered; what the chat already said of it stands. */
export const unsure = (list: Pending[], id: string): Pending[] => list.map((m) => (m.id === id && m.state === "sending" ? { ...m, state: "unsure" } : m));

export function setState(list: Pending[], id: string, state: PendingState, error?: string): Pending[] {
  return list.map((m) => (m.id === id ? { ...m, state, error } : m));
}
