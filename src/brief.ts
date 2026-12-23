/**
 * What an orchestrator's chat shows of a long message (ADR 0012): a short
 * part, the rest behind DETAILS. Agents mark the short part themselves (a
 * line `[deck:details]` under it); a message without the mark is cut here.
 * Nor does a report appear twice: what a MAIN writes in a turn that reports
 * began stands in that report's DETAILS, unless it is a note on several runs.
 * Pure; the view decides nothing.
 */
import type { Reports } from "./reports";
import type { ChatItem, ToolCall } from "./transcript";

const DETAILS_TAG = "[deck:details]";
const NOTE_TAG = "[deck:note]";
/** The most a short part holds when nobody marked one, and when someone did. */
const CUT = 280, MARKED = 600;

export interface Told {
  /** The message without any marks. */
  text: string;
  /** What stands above the details mark, when there is one. */
  brief?: string;
  /** Marked as the MAIN's own word to the user. */
  note?: true;
}

/** Takes the marks out of an agent's message, also one that is still being written. */
export function told(raw: string): Told {
  let text = raw;
  const note = text.trimStart().startsWith(NOTE_TAG);
  if (note) text = text.trimStart().slice(NOTE_TAG.length).trimStart();
  // The last line may be only the start of a mark so far.
  text = text.replace(/(^|\n)[ \t]*(\[deck:[a-z-]*)$/, (all, nl: string, end: string) => (DETAILS_TAG.startsWith(end) || NOTE_TAG.startsWith(end) ? nl : all));
  const at = /(?:^|\n)[ \t]*\[deck:details\][ \t]*(?=\n|$)/.exec(text);
  if (!at) return { text, ...(note ? { note } : {}) };
  const brief = text.slice(0, at.index).trim();
  const rest = text.slice(at.index + at[0].length).trim();
  return { text: [brief, rest].filter(Boolean).join("\n\n"), ...(brief ? { brief } : {}), ...(note ? { note } : {}) };
}

/** Whether `code`, **bold** and [links] that begin in `s` also end there. */
const whole = (s: string) => (s.match(/`/g)?.length ?? 0) % 2 === 0 && (s.match(/\*\*/g)?.length ?? 0) % 2 === 0
  && s.lastIndexOf("[") <= Math.max(s.lastIndexOf("]"), -1) && !/\]\([^)]*$/.test(s);

/** As many whole sentences of `s` as fit, at least one; a first one that is far too long is cut at a word. */
function sentences(s: string, max: number, count = Infinity): string {
  let end = 0, n = 0;
  for (const m of s.matchAll(/[.!?…]+["»”)*_`\]]*(?=\s|$)/g)) {
    const to = m.index + m[0].length;
    const head = s.slice(0, to);
    if (/(^|\n)\s*\d+\.$/.test(head) || !whole(head)) continue;
    if (n && to > max) break;
    end = to;
    if (++n >= count) break;
  }
  const got = end ? s.slice(0, end) : s;
  if (got.length <= max * 1.5) return got;
  for (let i = max; i > max / 2; i--) if (/\s/.test(got[i]) && whole(got.slice(0, i))) return `${got.slice(0, i).trimEnd()}…`;
  return `${got.slice(0, max).replace(/[*`[\]]/g, "")}…`;
}

const LIST = /^\s*(?:[-*+]|\d+[.)])\s+/;
/** The first words of a message that are neither a heading nor a table, a block of code or a rule. */
function opening(text: string): string {
  const lines = text.replace(/```[\s\S]*?(?:```|$)/g, "\n").split("\n");
  const from = lines.findIndex((l) => l.trim() && !/^\s*(?:#{1,6}\s|\||[-*_]{3,}\s*$)/.test(l));
  if (from < 0) return "";
  if (LIST.test(lines[from])) return lines[from].replace(LIST, "").trim();
  let to = from + 1;
  while (to < lines.length && lines[to].trim() && !LIST.test(lines[to]) && !/^\s*(?:#{1,6}\s|\|)/.test(lines[to])) to++;
  return lines.slice(from, to).join("\n").trim();
}

/** The question a message ends on: the user has to see it without opening anything. */
export function closingQuestion(text: string): string {
  const last = text.trim().split(/\n\s*\n|\n/).pop()?.replace(LIST, "").trim() ?? "";
  if (!/\?["»”)*_]*$/.test(last)) return "";
  // Only the question: what stands before it on the line may repeat the report.
  const q = /(?:^|[.!…]\s+)([^.!…]*\?["»”)*_]*)$/.exec(last)?.[1] ?? "";
  if (q && q.length <= 300 && whole(q)) return q;
  return last.length <= 200 ? last : "";
}

export interface Short { text: string; /** There is more to it than `text`. */ more: boolean }

/** The short part of a message. `handed`: it only tells that work was handed on, for which one sentence does. */
export function shortOf(t: Told, handed = false): Short {
  const text = t.text.trim();
  if (t.brief) {
    const b = t.brief.length <= MARKED ? t.brief : shortOf({ text: t.brief }).text;
    return { text: b, more: b !== text };
  }
  if (!handed && text.length <= CUT && text.split("\n").length <= 4) return { text, more: false };
  const open = opening(text);
  if (!open) return { text, more: false };
  const head = sentences(open, CUT, handed ? 1 : Infinity);
  const ask = closingQuestion(text);
  const short = ask && !head.includes(ask) ? `${head}\n\n${ask}` : head;
  return { text: short, more: short !== text };
}

/** A note stands on its own only when it is about several runs together: one task has one result. */
export const standsAlone = (note: boolean | undefined, about: string | undefined): boolean => !!note && !about;

/**
 * What a MAIN wrote in the turns its workers' reports began, by the report
 * it stands under (its item key), without what stands on its own.
 */
export function asides(items: readonly ChatItem[]): Map<string, string> {
  const out = new Map<string, string>();
  for (const it of items) {
    if (it.kind !== "assistant" || !it.after || it.summary || standsAlone(it.note, it.about)) continue;
    out.set(it.after, [out.get(it.after), it.text.trim()].filter(Boolean).join("\n\n"));
  }
  return out;
}

export interface ReportWords extends Short { /** All of it, for DETAILS. */ full: string }
/** A report as its card shows it: the worker's words, and behind DETAILS what the MAIN wrote about them. */
export function reportWords(said: string, aside = ""): ReportWords {
  // A run that said nothing (its turn failed): the MAIN's words are all there is.
  if (!said.trim()) return { ...shortOf({ text: aside }), full: aside };
  const own = told(said);
  const short = shortOf(own);
  if (!aside) return { ...short, full: own.text };
  // A question to the user is not left behind a button.
  const ask = /\?["»”)*_]*(?=\s|$)/.test(short.text) ? "" : closingQuestion(aside);
  return { text: ask ? `${short.text}\n\n${ask}` : short.text, more: true, full: `${own.text}\n\n---\n\n**MAIN**\n\n${aside}` };
}

/**
 * The items a MAIN's chat does not show. One task is two messages: that it
 * was handed on, and its result. So of the reports a run made since it was
 * last asked something (`work start`, `work send`, the user's answer from
 * this chat) only the latest stands; the MAIN's words about a report are in
 * its card already; and its dealings with workers are not shown at all.
 */
export function leftOut(items: readonly ChatItem[], reports: Reports = {}): Set<string> {
  const out = new Set<string>();
  /** The report that stands for a run so far. */
  const standing = new Map<string, { key: string; worker: string; ts: number; result: boolean }>();
  const answers = Object.values(reports).flatMap((r) => (r.replies ?? []).map((g) => ({ run: r.run, at: g.at })));
  const asked = (worker: string) => { for (const [run, s] of standing) if (s.worker === worker) standing.delete(run); };
  for (const it of items) {
    if (it.kind === "tools") {
      for (const c of it.calls) for (const w of askedIn(c, standing)) asked(w);
      if (it.calls.every(staffWork)) out.add(it.key);
    } else if (it.kind === "report") {
      const { event, worker, what } = it.note;
      const run = reports[event]?.run ?? worker;
      const last = standing.get(run);
      if (last && !answers.some((a) => a.run === run && a.at > last.ts && a.at <= it.ts)) {
        // That a run with a result is closed is no result.
        if (what === "closed" && last.result) { out.add(it.key); continue; }
        out.add(last.key);
      }
      standing.set(run, { key: it.key, worker, ts: it.ts, result: what === "completed" || what === "failed" });
    }
  }
  // The MAIN's own words: about a report, or before the one that says the work was handed on.
  let before: string[] = [];
  for (const it of items) {
    if (it.kind === "user" || it.kind === "report") before = [];
    if (it.kind !== "assistant") continue;
    if (it.after) { if (out.has(it.after) || it.summary || !standsAlone(it.note, it.about)) out.add(it.key); continue; }
    if (it.handed) { for (const k of before) out.add(k); before = []; }
    if (it.summary || it.text.length <= CUT) before.push(it.key);
  }
  return out;
}

const commandOf = (c: Pick<ToolCall, "name" | "input">): string => {
  const command = (c.input as { command?: unknown } | null)?.command;
  return (c.name === "Bash" || c.name === "PowerShell") && typeof command === "string" ? command : "";
};
const SERVER = /["']?[^\s"'&|;]*deck-server(?:\.exe)?["']?/;
/** The workers with a standing report that a call gives something new to do. */
function askedIn(c: ToolCall, standing: ReadonlyMap<string, { worker: string }>): string[] {
  const command = commandOf(c);
  if (!command || c.isError) return [];
  const sent = [...command.matchAll(new RegExp(`${SERVER.source}\\s+work\\s+send\\s+["']?([^\\s"']+)`, "g"))].map((m) => m[1]);
  // A start with a key goes to the open worker of that key: its answer names it.
  const started = new RegExp(`${SERVER.source}\\s+work\\s+start\\b`).test(command)
    ? [...standing.values()].map((s) => s.worker).filter((w) => (c.result ?? "").split(/[^\w:-]+/).includes(w)) : [];
  return [...sent, ...started];
}

/** A step that only deals with workers (`deck-server work …`, perhaps through `head` or `jq`) and did not fail. */
function staffWork(c: ToolCall): boolean {
  let s = commandOf(c);
  if (!s || c.isError) return false;
  // Task texts are not commands: here-documents and quoted words go first.
  s = s.replace(/<<-?\s*(["']?)(\w+)\1([^\n]*)\n[\s\S]*?\n\s*\2(?=\s|\)|$)/g, " Q $3 ")
    .replace(/["'][^"'\n]*deck-server(?:\.exe)?["']/g, "deck-server")
    .replace(/'[^']*'/g, "Q").replace(/\$\(\s*cat\s+Q\s*\)/g, "Q")
    .replace(/"((?:[^"\\]|\\[\s\S])*)"/g, (all, body: string) => (/\$\(|(?<!\\)`/.test(body) ? all : "Q"))
    .replace(/\\\r?\n/g, " ").replace(/\d?>\s*(?:&\d|\/dev\/null)/g, " ");
  if (/[`<>]|\$\(/.test(s)) return false;
  const parts = s.split(/&&|\|\||[;|&\n]/).map((x) => x.trim()).filter((x) => x && !x.startsWith("#"));
  const deals = (x: string) => /^(?:\w+=\S*\s+)*\S*deck-server(?:\.exe)?\s+(?:work\b|construct\s+(?:list|help)\b)/.test(x);
  return parts.some(deals) && parts.every((x) => deals(x) || /^(?:\w+=\S*|(?:cd|cat|echo|printf|head|tail|grep|jq|sleep|wc|sort|true|sed\s+-n)(?:\s.*)?)$/.test(x));
}

/** A call that hands work to a worker. */
export const handsOn = (name: string, input: unknown): boolean => {
  const command = (input as { command?: unknown } | null)?.command;
  return name === "Bash" && typeof command === "string" && /deck-server(?:\.exe)?["']?\s+work\s+(?:start|send)\b/.test(command);
};
