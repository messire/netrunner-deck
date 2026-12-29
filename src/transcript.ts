/**
 * Claude Code transcript (`~/.claude/projects/<cwd>/<session>.jsonl`) → chat
 * items. Pure: the Rust side hands over raw lines, this module decides what
 * they mean. One line per event; the ones that matter for a conversation:
 *   user      message.content: string | [{text}|{image}|{tool_result}]
 *   assistant message.content: [{text}|{thinking}|{tool_use}]  (one block per line;
 *             `thinking` carries the API's thinking summary, which the CLI
 *             shows inline as a message marked "· summary")
 *   system    subtype + content (away_summary, …)
 *   ai-title  the session's title
 * Everything else (api-request blobs, bookkeeping) is ignored. Sidechain
 * (subagent) and meta lines are ignored too. A string too long for a page is
 * a mark in the text (src/elided.ts).
 */

import { splitAttachments } from "./attach";
import { handsOn, told } from "./brief";
import { dropHead, elidedOf, firstLineOf, hasMarks, headOf, markOf, withMarks, withoutMarks } from "./elided";
export type Block =
  /** `reply`: the user's answer to one of this session's reports, given in its owner's chat (ADR 0012). */
  | { kind: "user"; uuid: string; ts: number; text: string; images: string[]; parent?: string; reply?: ReplyHead; sent?: string }
  /** What deck-server told this chat about a run it started; `mid`: while a turn was going on. */
  | { kind: "report"; uuid: string; ts: number; note: WorkerNote; mid: boolean }
  | { kind: "compact"; uuid: string; ts: number; text: string }
  | { kind: "assistant"; uuid: string; ts: number; msgId: string; text: string; summary?: boolean }
  | { kind: "tool_use"; uuid: string; ts: number; msgId: string; id: string; name: string; input: unknown }
  | { kind: "tool_result"; uuid: string; ts: number; toolUseId: string; text: string; isError: boolean }
  | { kind: "system"; uuid: string; ts: number; subtype: string; text: string }
  | { kind: "title"; ts: number; text: string }
  | { kind: "task_note"; ts: number; note: TaskNote }
  /** Tokens in the context at this model call (input + cache), for the turn's meter. */
  | { kind: "usage"; ts: number; ctx: number }
  /** The transcript has these messages of the user, although no block is made of them. */
  | { kind: "seen"; ids: string[] };

/** One event of a `[deck:worker-events]` line: which run it is about is the server's to say (by `event`). */
export interface WorkerNote { event: string; worker: string; label: string; turn: number; what: "completed" | "failed" | "blocked" | "closed" }
/**
 * The words before the user's own in an answer: `head` as sent, `quote` the message answered.
 * `by` and `at` (its author and time) only when it is one of this conversation (`quoteHead`, src/reports.ts).
 */
export interface ReplyHead { head: string; quote: string; by?: "user" | "assistant"; at?: number }

/** All an orchestrator writes when a worker's report, which stands right above, needs no word from it: not shown. */
const SILENT_TAG = "[deck:nothing-to-add]";
/** An agent's words without that mark, where it stands alone or at the end. */
export const spoken = (text: string): string => (text.trimEnd().endsWith(SILENT_TAG) ? text.trimEnd().slice(0, -SILENT_TAG.length).trimEnd() : text);
/** A reply being written that is, so far, only the start of the mark. */
export const maybeSilent = (text: string): boolean => { const t = text.trim(); return !!t && SILENT_TAG.startsWith(t); };

const WORKER_TAG = "[deck:worker-events]";
/** Every event a worker signal names, in its order. */
export function workerNotes(text: string): WorkerNote[] {
  if (!text.startsWith(WORKER_TAG)) return [];
  const each = /(\S+)(?: \[([^\]]*)\])? (?:turn (\d+) (completed|failed|waits for the user)|was closed) \(event ([^)\s]+)\)/g;
  return [...text.matchAll(each)].map(([, worker, label, turn, what, event]) => ({
    event, worker, label: label ?? "", turn: Number(turn ?? 0),
    what: what === "waits for the user" ? "blocked" : (what as "completed" | "failed" | undefined) ?? "closed",
  }));
}

/** What it says of a task's steps, which are no workers: each as it stands there. */
const stepNotes = (text: string): string =>
  [...text.matchAll(/(?<=^\[deck:worker-events\] |; )task \S+ needs a look: [^();]* \(event [^)\s]+\)/g)].map(([said]) => said).join("; ");

const quoted = (head: string, what: string, lines: string): ReplyHead => {
  const quote = lines.trimEnd().split("\n").map((l) => l.replace(/^> ?/, "")).join("\n");
  const own = /^message by=(user|assistant)(?: at=(\S+))?/.exec(what);
  if (!own) return { head, quote: told(quote).text };
  const at = Date.parse(own[2] ?? "");
  return { head, quote, by: own[1] as "user" | "assistant", ...(Number.isFinite(at) ? { at } : {}) };
};
/** How an answer to a report or to a message begins. */
export const isAnswer = (head: string): boolean => head.startsWith("[deck:reply-to ");
/** An answer to a report or to a message, taken apart; null for any other text. */
export function replyOf(text: string): { reply: ReplyHead; text: string } | null {
  const head = headOf(text);
  const m = /^\[deck:reply-to ([^\]]*)\][^\n]*\n((?:>[^\n]*(?:\n|$))+)\n?/.exec(head);
  // (The quote may go on in what was left out: where the user's own words begin is not known then.)
  if (!m || (head !== text && m[0].length === head.length)) return null;
  return { reply: quoted(m[0], m[1], m[2]), text: dropHead(text, m[0].length) };
}
/** A text as it is drawn, its quotes apart: one that was left out until now, or several messages that were taken as one. */
export function withQuotes(text: string): (string | ReplyHead)[] {
  const out: (string | ReplyHead)[] = [];
  let at = 0;
  for (const m of text.matchAll(/^\[deck:reply-to ([^\]]*)\][^\n]*\n((?:>[^\n]*(?:\n|$))+)\n?/gm)) {
    if (m.index > at) out.push(text.slice(at, m.index));
    out.push(quoted(m[0], m[1], m[2]));
    at = m.index + m[0].length;
  }
  if (at < text.length) out.push(text.slice(at));
  return out;
}
/** The user's words, once what was left out of them is there: without the quote before them and the file list after them. */
export function readUser(raw: string): { text: string; files: string[]; reply?: ReplyHead } {
  const r = replyOf(raw);
  return { ...splitAttachments(r ? r.text : raw), ...(r ? { reply: r.reply } : {}) };
}
/** The same for the agent's words: without Deck's marks. */
export const readAgent = (raw: string): string => told(spoken(raw)).text;

/**
 * How a background task ended, as Claude Code tells the model: a
 * `<task-notification>` (task id, the call that started it, status, summary)
 * injected as a user message the chat does not show.
 */
export interface TaskNote { taskId: string; toolUseId: string; status: string; summary: string; ts: number }

const tagOf = (body: string, name: string) => new RegExp(`<${name}>([\\s\\S]*?)</${name}>`).exec(body)?.[1]?.trim() ?? "";

/** Every `<task-notification>` in a text; of a long one that was left out, what its beginning says. */
export function taskNotes(text: string, ts: number): TaskNote[] {
  const out: TaskNote[] = [];
  const head = headOf(text), cut = head !== text;
  for (const m of head.matchAll(cut ? /<task-notification>([\s\S]*?)(?:<\/task-notification>|$)/g : /<task-notification>([\s\S]*?)<\/task-notification>/g)) {
    // (Its last tag may have no end.)
    const open = cut ? /<([a-z-]+)>([^<]*)$/.exec(m[1]) : null;
    const body = open ? `${m[1]}…</${open[1]}>` : m[1];
    const note = { taskId: tagOf(body, "task-id"), toolUseId: tagOf(body, "tool-use-id"), status: tagOf(body, "status") || "completed", summary: tagOf(body, "summary"), ts };
    if (note.taskId || note.toolUseId) out.push(note);
  }
  return out;
}

/** The texts of a line that can carry a notification (a user message, a queued command). */
function lineTexts(o: Record<string, unknown>): string[] {
  const out = [str(o.content)];
  const content = rec(o.message)?.content;
  if (typeof content === "string") out.push(content);
  else if (Array.isArray(content)) for (const p of content) out.push(str(rec(p)?.text));
  return out.filter(Boolean);
}

const str = (v: unknown): string => (typeof v === "string" ? v : "");
const rec = (v: unknown): Record<string, unknown> | null => (typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Record<string, unknown>) : null);

function tsOf(o: Record<string, unknown>): number {
  const t = o.timestamp;
  if (typeof t === "number") return t;
  const ms = Date.parse(str(t));
  return Number.isFinite(ms) ? ms : 0;
}

/** Text of a tool_result `content`: a string, or text parts of an array. */
function resultText(content: unknown): string {
  if (typeof content === "string") return content;
  if (Array.isArray(content)) return content.map((p) => str(rec(p)?.text)).filter(Boolean).join("\n");
  return "";
}

/** A transcript image block's source as something an <img> can show ("" when unknown). */
function imageUrl(source: unknown): string {
  const src = rec(source);
  if (!src) return "";
  if (src.type === "base64" && typeof src.data === "string") return `data:${str(src.media_type) || "image/png"};base64,${src.data}`;
  if (src.type === "url") return str(src.url);
  return "";
}

/**
 * A user turn's text as the chat shows it. Slash commands are recorded as
 * `<command-name>/x</command-name><command-args>…</command-args>` (plus the
 * expanded prompt in a later, meta line): shown as `/x …`. Other tagged
 * payloads (`<local-command-stdout>`, system reminders) are not the user's words.
 */
export function userText(raw: string): string {
  const text = raw.trim(), head = headOf(text);
  if (!head.trimStart().startsWith("<")) return text;
  const name = /<command-name>([\s\S]*?)<\/command-name>/.exec(head)?.[1]?.trim();
  if (!name) return "";
  // Its words go on in what was left out.
  const cut = head !== text ? /<command-args>(?![\s\S]*<\/command-args>)/.exec(head) : null;
  if (cut) return `${name.startsWith("/") ? name : `/${name}`} ${dropHead(text, cut.index + cut[0].length)}`;
  const args = /<command-args>([\s\S]*?)<\/command-args>/.exec(head)?.[1]?.trim() ?? "";
  return `${name.startsWith("/") ? name : `/${name}`}${args ? ` ${args}` : ""}`;
}

/** The continuation summary Claude Code injects as a user turn after compacting the context. */
const COMPACT_MARK = "This session is being continued from a previous conversation";
const isCompact = (text: string, o: Record<string, unknown>) => headOf(text).startsWith(COMPACT_MARK) || (o.isCompactSummary === true && hasMarks(text));

/** Tokens a model call's `usage` puts in the context; 0 when unknown. */
export function contextOf(usage: unknown): number {
  const u = rec(usage);
  const n = (v: unknown) => (typeof v === "number" && Number.isFinite(v) ? v : 0);
  return u ? n(u.input_tokens) + n(u.cache_read_input_tokens) + n(u.cache_creation_input_tokens) : 0;
}

/** Subtype of the item that stands for a line left out as a whole. */
export const LEFT_OUT = "left_out";

/** Parse one JSONL line into zero or more blocks. Never throws. */
export function parseLine(line: string): Block[] {
  let o: Record<string, unknown> | null;
  try { o = rec(JSON.parse(line)); } catch { return []; }
  if (!o) return [];
  const out = blocksOf(o, line);
  if (o.isSidechain === true || o.isMeta === true) return out;
  const at = rec(o.attachment);
  const id = o.type === "user" ? str(o.uuid) : o.type === "attachment" && at?.type === "queued_command" ? str(at.source_uuid) : "";
  const shown = out.some((b) => ("uuid" in b && b.uuid === id) || (b.kind === "user" && b.sent === id));
  return id && !shown ? [...out, { kind: "seen", ids: [id] }] : out;
}
function blocksOf(o: Record<string, unknown>, line: string): Block[] {
  if (line.includes('"deck_elided"')) {
    // Too long as a whole: what it is shows once it is opened.
    const whole = elidedOf(o);
    if (whole) return [{ kind: "system", uuid: `line:${whole.offset}`, ts: 0, subtype: LEFT_OUT, text: markOf(whole) }];
    o = withMarks(o) as Record<string, unknown>;
  }
  if (o.isSidechain === true) return [];
  if (line.includes("task-notification>")) {
    // (An answer may quote one: it is the user's message all the same.)
    const notes = lineTexts(o).filter((t) => !isAnswer(headOf(t))).flatMap((t) => taskNotes(t, tsOf(o)));
    if (notes.length) return notes.map((note) => ({ kind: "task_note", ts: note.ts, note }));
  }
  if (o.isMeta === true) return [];
  const type = str(o.type);
  const ts = tsOf(o);
  const uuid = str(o.uuid);
  if (type === "ai-title") {
    const text = withoutMarks(str(o.title) || str(o.content) || str(o.text));
    return text ? [{ kind: "title", ts, text }] : [];
  }
  if (type === "system") {
    const text = str(o.content);
    return text ? [{ kind: "system", uuid, ts, subtype: str(o.subtype) || "system", text }] : [];
  }
  // Lines deck-server writes into a chat itself (ADR 0011) are not the user's
  // words: a signal about the session's workers, a message from another session.
  const deck = (text: string, mid = false): Block[] | null => {
    const head = headOf(text);
    const notes: Block[] = workerNotes(head).map((note) => ({ kind: "report", uuid, ts, note, mid }));
    if (notes.length && head === text) {
      const steps = stepNotes(head);
      return steps ? [...notes, { kind: "system", uuid, ts, subtype: "workers", text: steps }] : notes;
    }
    const signal = /^\[deck:worker-events\]\s*/.exec(head);
    // (Events may stand in what was left out, too.)
    if (signal) return [...notes, { kind: "system", uuid, ts, subtype: "workers", text: dropHead(text, signal[0].length) }];
    const from = /^\[deck:from ([^\]]+)\]\s*/.exec(head);
    return from ? [{ kind: "system", uuid, ts, subtype: `from ${from[1]}`, text: dropHead(text, from[0].length) }] : null;
  };
  const parent = str(o.parentUuid) || undefined;
  const user = (text: string, images: string[] = [], sent = ""): Block => {
    const r = replyOf(text);
    return { kind: "user", uuid, ts, text: r ? r.text : text, images, parent, ...(r ? { reply: r.reply } : {}), ...(sent ? { sent } : {}) };
  };
  // A message the user sent while the agent worked: Claude Code takes it in
  // between two steps of the turn and records it as a queued command.
  if (type === "attachment") {
    const at = rec(o.attachment);
    if (at?.type !== "queued_command") return [];
    const prompt = at.prompt;
    const text = userText(typeof prompt === "string" ? prompt : Array.isArray(prompt) ? prompt.map((x) => str(rec(x)?.text)).join("\n") : "");
    return text ? deck(text, true) ?? [user(text, [], str(at.source_uuid))] : [];
  }
  const message = rec(o.message);
  if (!message) return [];
  const content = message.content;
  if (type === "user") {
    if (typeof content === "string") {
      const text = userText(content);
      if (text && isCompact(text, o)) return [{ kind: "compact", uuid, ts, text }];
      return text ? deck(text) ?? [user(text)] : [];
    }
    if (!Array.isArray(content)) return [];
    const out: Block[] = [];
    const texts: string[] = [];
    const images: string[] = [];
    for (const part of content) {
      const p = rec(part);
      if (!p) continue;
      if (p.type === "tool_result") out.push({ kind: "tool_result", uuid, ts, toolUseId: str(p.tool_use_id), text: resultText(p.content), isError: p.is_error === true });
      else if (p.type === "text") texts.push(str(p.text));
      else if (p.type === "image") images.push(imageUrl(p.source));
    }
    const text = userText(texts.join("\n"));
    const own = text && !images.length ? deck(text) : null;
    if (own) out.push(...own);
    else if (text && isCompact(text, o) && !images.length) out.push({ kind: "compact", uuid, ts, text });
    else if (text || images.length) out.push(user(text, images));
    return out;
  }
  if (type === "assistant") {
    if (!Array.isArray(content)) return [];
    const msgId = str(message.id);
    const out: Block[] = [];
    for (const part of content) {
      const p = rec(part);
      if (!p) continue;
      if (p.type === "text") { const text = str(p.text); if (text.trim()) out.push({ kind: "assistant", uuid, ts, msgId, text }); }
      else if (p.type === "thinking") { const text = str(p.thinking).trim(); if (text) out.push({ kind: "assistant", uuid, ts, msgId, text, summary: true }); }
      else if (p.type === "tool_use") out.push({ kind: "tool_use", uuid, ts, msgId, id: str(p.id), name: str(p.name), input: p.input });
    }
    const ctx = contextOf(message.usage);
    if (out.length && ctx) out.push({ kind: "usage", ts, ctx });
    return out;
  }
  return [];
}

// ---- chat model -------------------------------------------------------------

export interface ToolCall { id: string; name: string; summary: string; input: unknown; result?: string; isError?: boolean; ts: number }
export type ChatItem =
  | { kind: "user"; key: string; ts: number; text: string; images: string[]; files: string[]; at?: string | null; reply?: ReplyHead;
      /** The id it was sent with, when its line has another one. */
      sent?: string }
  | { kind: "compact"; key: string; ts: number; text: string }
  | { kind: "assistant"; key: string; ts: number; text: string; msgId: string; summary: boolean; ctx?: number;
      /** The report this message was written for, when its turn was begun by reports of one run only. */
      about?: string;
      /** The part above its details mark, and whether it is marked as a note (src/brief.ts). */
      brief?: string; note?: true;
      /** Key of the report it follows, in a turn that reports began. */
      after?: string;
      /** Written after work was handed to a worker in the user's turn. */
      handed?: true }
  | { kind: "report"; key: string; ts: number; note: WorkerNote }
  | { kind: "tools"; key: string; ts: number; calls: ToolCall[]; ctx?: number; after?: string }
  | { kind: "system"; key: string; ts: number; subtype: string; text: string };

export interface ChatState { items: ChatItem[]; title: string | null; pendingTools: number; taskNotes: TaskNote[]; forks?: number;
  /** What a reply written now is about (see the assistant item). */
  about?: string;
  /** The same for `after` and `handed` of the assistant item. */
  after?: string; handed?: boolean }

/** One-line description of a tool call for the collapsed card. */
export function toolSummary(name: string, input: unknown): string {
  return withoutMarks(summaryOf(name, input));
}
function summaryOf(name: string, input: unknown): string {
  const i = rec(input) ?? {};
  const first = (keys: string[]) => keys.map((k) => str(i[k])).find(Boolean) ?? "";
  switch (name) {
    case "Bash": return first(["description"]) || firstLine(str(i.command));
    case "Read": case "Write": case "Edit": case "NotebookEdit": return str(i.file_path);
    case "Glob": case "Grep": return `${str(i.pattern)}${i.path ? ` in ${str(i.path)}` : ""}`;
    case "WebFetch": case "WebSearch": return first(["url", "query"]);
    case "Skill": return first(["skill"]);
    case "Agent": case "Task": return first(["description", "prompt"]);
    case "AskUserQuestion": return "question for you";
    case "TodoWrite": return "todo list";
    default: {
      const firstStr = Object.values(i).find((v) => typeof v === "string" && v.trim()) as string | undefined;
      return firstStr ? firstLine(firstStr) : "";
    }
  }
}
const firstLine = (s: string) => withoutMarks(s).split("\n")[0].slice(0, 160);

/**
 * Folds blocks into chat items incrementally: consecutive assistant text of
 * one message is one bubble; a run of tool calls (with their results, matched
 * by id, even when the result arrives much later) is one tools card; user
 * turns and system notes stand alone. `push` takes only the new blocks;
 * `state()` returns the items with every item touched since the last call
 * replaced by a fresh object (so a keyed list re-renders just those) while
 * untouched items keep their identity.
 */
/**
 * Pure. The transcript shows this text of the agent already, in the current
 * turn or the one before it (right after a send the new prompt is there
 * while the live stream still holds the reply before). A few letters are
 * found everywhere: a short text has to be the end of a message.
 */
export function written(items: readonly ChatItem[], text: string): boolean {
  if (!text) return false;
  let users = 0;
  for (let i = items.length - 1; i >= 0; i--) {
    const it = items[i];
    if (it.kind === "user" && ++users > 1) return false;
    if (it.kind !== "assistant") continue;
    const all = it.text.trim();
    if (text.length < 40 ? all === text || all.endsWith(`\n${text}`) : all.includes(text.slice(0, 200))) return true;
  }
  return false;
}

export class ChatBuilder {
  private items: ChatItem[] = [];
  private byTool = new Map<string, ToolCall>();
  private owner = new Map<string, number>(); // tool id → index of its tools item
  private dirty = new Set<number>();
  private pending = new Set<string>();
  private notes = new Map<string, TaskNote>();
  private notesList: TaskNote[] = [];
  /** Items there were once the blocks of this uuid were in: where a later branch can start. */
  private upTo = new Map<string, number>();
  private lastUuid = "";
  /** Every message that was read, those of a dropped branch too; a user's also by the id it was sent with. */
  private seen = new Set<string>();
  /** The agent's messages with words, by the id the node's record names its last answer by. */
  private replies = new Set<string>();
  /** The last reply (or tool call) of the agent: where an edit of the next user message goes back to. */
  private lastAgent = "";
  private agentAt = new Map<string, string>();
  private forks = 0;
  /** The report the current turn is about, its worker and the line it came in; several runs, or the user's own turn: none. */
  private about: { event: string; worker: string; uuid: string } | null = null;
  private aboutMany = "";
  /** The last report of the current turn, when reports began it. */
  private after = "";
  private handed = false;
  title: string | null = null;

  /**
   * A user message whose parent is a message already shown, but not the
   * last one: the conversation was taken back there (a message was edited,
   * `--resume-session-at`) and goes on from it. What followed the parent is
   * the old branch, no longer part of the conversation: it is dropped.
   */
  private fork(parent: string): void {
    const n = this.upTo.get(parent);
    if (n === undefined || n >= this.items.length) return;
    this.items.length = n;
    for (const i of [...this.dirty]) if (i >= n) this.dirty.delete(i);
    for (const [id, i] of [...this.owner]) if (i >= n) { this.owner.delete(id); this.pending.delete(id); }
    for (const [u, i] of [...this.upTo]) if (i > n) { this.upTo.delete(u); this.agentAt.delete(u); }
    this.lastAgent = this.agentAt.get(parent) ?? "";
    this.forks++;
  }

  /** The transcript has this message. */
  has(uuid: string): boolean { return !!uuid && this.seen.has(uuid); }
  hasReply(id: string): boolean { return this.replies.has(id); }

  push(blocks: Block[]): void {
    for (const b of blocks) {
      if (b.kind === "seen") { for (const id of b.ids) this.seen.add(id); continue; }
      // (A line with a tool result and text gives two blocks of one uuid: not a branch.)
      if (b.kind === "user" && b.parent && b.parent !== this.lastUuid && b.uuid !== this.lastUuid) this.fork(b.parent);
      this.add(b);
      const uuid = "uuid" in b ? b.uuid : "";
      if (b.kind === "user" && b.sent) this.seen.add(b.sent);
      if (b.kind === "assistant" && !b.summary && b.msgId) this.replies.add(b.msgId);
      if (uuid) {
        this.seen.add(uuid);
        this.upTo.set(uuid, this.items.length);
        this.lastUuid = uuid;
        if (b.kind === "assistant" || b.kind === "tool_use") this.lastAgent = uuid;
        this.agentAt.set(uuid, this.lastAgent);
      }
    }
  }

  private add(b: Block): void {
    {
      const lastIdx = this.items.length - 1;
      const last = this.items[lastIdx];
      switch (b.kind) {
        case "title": this.title = b.text; break;
        case "usage":
          if (last && (last.kind === "assistant" || last.kind === "tools") && last.ctx !== b.ctx) { last.ctx = b.ctx; this.dirty.add(lastIdx); }
          break;
        case "task_note": {
          const k = b.note.taskId || b.note.toolUseId;
          if (!this.notes.has(k)) { this.notes.set(k, b.note); this.notesList = [...this.notes.values()]; }
          break;
        }
        case "report": {
          // One line may name several runs, and one that comes while a turn goes on adds to what
          // that turn is about: only a turn about a single run belongs to it.
          const { event, worker } = b.note;
          const same = b.uuid === this.about?.uuid || b.uuid === this.aboutMany;
          const joins = same || b.mid;
          if (joins && this.about?.worker !== worker) { this.about = null; this.aboutMany = b.uuid; }
          else this.about = { event, worker, uuid: b.uuid };
          // One that comes into the user's own turn leaves it the user's.
          const key = `r:${b.uuid}:${event}`;
          if (!b.mid || this.after) { this.after = key; this.handed = false; }
          this.items.push({ kind: "report", key, ts: b.ts, note: b.note });
          break;
        }
        case "user": {
          this.about = null; this.after = ""; this.handed = false;
          const { text, files } = splitAttachments(b.text);
          // Edited, the conversation goes back to the agent's last message before it (none: it was the first message).
          const at = this.lastAgent || (b.parent ?? null);
          this.items.push({ kind: "user", key: b.uuid || `u${b.ts}`, ts: b.ts, text, images: b.images, files, at, ...(b.reply ? { reply: b.reply } : {}), ...(b.sent ? { sent: b.sent } : {}) });
          break;
        }
        case "compact": this.about = null; this.after = ""; this.items.push({ kind: "compact", key: b.uuid || `c${b.ts}`, ts: b.ts, text: b.text }); break;
        case "system": this.items.push({ kind: "system", key: b.uuid || `s${b.ts}`, ts: b.ts, subtype: b.subtype, text: b.text }); break;
        case "assistant":
        {
          const summary = b.summary === true;
          const { text, brief, note } = summary ? { text: b.text } as ReturnType<typeof told> : told(spoken(b.text));
          if (!text && b.text) break;
          if (last?.kind === "assistant" && b.msgId && last.msgId === b.msgId && last.summary === summary) {
            if (brief && !last.brief) last.brief = `${last.text}\n\n${brief}`;
            if (note) last.note = note;
            last.text += (last.text.endsWith("\n") ? "" : "\n\n") + text; this.dirty.add(lastIdx);
          } else this.items.push({ kind: "assistant", key: summary ? `th:${b.uuid || b.msgId}` : b.msgId || b.uuid, ts: b.ts, text, msgId: b.msgId, summary, ...(this.about ? { about: this.about.event } : {}),
            ...(brief ? { brief } : {}), ...(note ? { note } : {}), ...(this.after ? { after: this.after } : {}), ...(this.handed ? { handed: true as const } : {}) });
          break;
        }
        case "tool_use": {
          const call: ToolCall = { id: b.id, name: b.name, summary: toolSummary(b.name, b.input), input: b.input, ts: b.ts };
          this.byTool.set(b.id, call);
          if (!this.after && handsOn(b.name, b.input)) this.handed = true;
          this.pending.add(b.id);
          if (last?.kind === "tools") { last.calls.push(call); this.dirty.add(lastIdx); this.owner.set(b.id, lastIdx); }
          else { this.items.push({ kind: "tools", key: `t${b.uuid || b.id}`, ts: b.ts, calls: [call], ...(this.after ? { after: this.after } : {}) }); this.owner.set(b.id, this.items.length - 1); }
          break;
        }
        case "tool_result": {
          const call = this.byTool.get(b.toolUseId);
          if (call) {
            call.result = b.text; call.isError = b.isError;
            this.pending.delete(b.toolUseId);
            const i = this.owner.get(b.toolUseId);
            if (i !== undefined) this.dirty.add(i);
          }
          break;
        }
      }
    }
  }

  /** Current chat; touched items (and their tool calls) come back as new objects. */
  state(): ChatState {
    for (const i of this.dirty) {
      const it = this.items[i];
      if (it.kind === "tools") {
        const calls = it.calls.map((c) => ({ ...c }));
        this.items[i] = { ...it, calls };
        for (const c of calls) this.byTool.set(c.id, c); // later results must land on the live copies
      } else {
        this.items[i] = { ...it };
      }
    }
    this.dirty.clear();
    return { items: [...this.items], title: this.title, pendingTools: this.pending.size, taskNotes: this.notesList, forks: this.forks, ...(this.about ? { about: this.about.event } : {}), ...(this.after ? { after: this.after } : {}), ...(this.handed ? { handed: true } : {}) };
  }
}

/** One-shot fold (tests, tools): a builder fed everything at once. */
export function buildChat(blocks: Block[]): ChatState {
  const b = new ChatBuilder();
  b.push(blocks);
  return b.state();
}

/** A background task still running: a pending `Agent`/`Task` call, or a `Bash` started with `run_in_background`. */
export interface Background { id: string; kind: "agent" | "shell"; label: string; since: number; detail?: string }

/** Every background task without a result yet, oldest first — the CLI's own panel cuts this list, the transcript does not. */
export function backgroundTasks(items: ChatItem[]): Background[] {
  const out: Background[] = [];
  for (const it of items) {
    if (it.kind !== "tools") continue;
    for (const c of it.calls) {
      if (c.result !== undefined) continue;
      const input = rec(c.input) ?? {};
      if (c.name === "Agent" || c.name === "Task") {
        out.push({ id: c.id, kind: "agent", label: str(input.description) || firstLineOf(str(input.prompt)).slice(0, 80) || c.name, since: c.ts, detail: str(input.subagent_type) || undefined });
      } else if (c.name === "Bash" && input.run_in_background === true) {
        out.push({ id: c.id, kind: "shell", label: str(input.description) || firstLineOf(str(input.command)).slice(0, 80), since: c.ts });
      }
    }
  }
  return out;
}

/** Per user turn: when it was asked, when the agent last acted, and how long that took (ms); `open` while no later turn exists. */
export interface Turn { start: number; end: number; ms: number; lastIndex: number; open: boolean; /** Context at the turn's last model call. */ ctx?: number }

/** Turns keyed by the index of their last item, so the view can draw a footer after it. Items before the first user message form no turn. */
export function turnFooters(items: ChatItem[]): Map<number, Turn> {
  const out = new Map<number, Turn>();
  let start = -1;
  let startTs = 0;
  let lastTs = 0;
  let last = -1;
  let acted = false;
  let ctx: number | undefined;
  const close = (open: boolean) => { if (start >= 0 && acted) out.set(last, { start: startTs, end: lastTs, ms: Math.max(0, lastTs - startTs), lastIndex: last, open, ...(ctx ? { ctx } : {}) }); };
  items.forEach((it, i) => {
    if (it.kind === "user") { close(false); start = i; startTs = it.ts; lastTs = it.ts; last = i; acted = false; ctx = undefined; return; }
    if (it.kind === "compact") return;
    if (start < 0) return;
    acted = acted || it.kind === "assistant" || it.kind === "tools";
    if ((it.kind === "assistant" || it.kind === "tools") && it.ctx) ctx = it.ctx;
    last = i;
    const ts = it.kind === "tools" ? Math.max(it.ts, ...it.calls.map((c) => c.ts)) : it.ts;
    if (ts > lastTs) lastTs = ts;
  });
  close(true);
  return out;
}

/** `45k`, `1.2M` tokens. */
export function fmtTokens(n: number): string {
  return n >= 1_000_000 ? `${(n / 1_000_000).toFixed(n % 1_000_000 ? 1 : 0)}M` : `${Math.round(n / 1000)}k`;
}

/** The meter part of a turn's footer: `ctx 45k/200k · 5h 42%` (parts left out when unknown). */
export function meterText(ctx: number | undefined, window: number | null, fiveHourPct: number | null): string {
  const parts: string[] = [];
  if (ctx) parts.push(`ctx ${fmtTokens(ctx)}${window ? `/${fmtTokens(window)}` : ""}`);
  if (fiveHourPct !== null) parts.push(`5h ${Math.round(fiveHourPct)}%`);
  return parts.join(" · ");
}

/** `13s`, `2m 05s`, `1h 12m`. */
export function fmtDuration(ms: number): string {
  const s = Math.round(ms / 1000);
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m ${String(s % 60).padStart(2, "0")}s`;
  return `${Math.floor(s / 3600)}h ${String(Math.floor((s % 3600) / 60)).padStart(2, "0")}m`;
}
