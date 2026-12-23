/**
 * What an orchestrator's chat shows of a long message (ADR 0012): a short
 * part, the rest behind DETAILS. Agents mark the short part themselves (a
 * line `[deck:details]` under it); a message without the mark is cut here.
 * Nor does a report appear twice: what a MAIN writes in a turn that reports
 * began stands in that report's DETAILS, unless it is marked as a note.
 * Pure; the view decides nothing.
 */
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

/**
 * What a MAIN wrote in the turns its workers' reports began, by the report
 * it stands under (its item key), its notes left out: those are shown.
 */
export function asides(items: readonly ChatItem[]): Map<string, string> {
  const out = new Map<string, string>();
  for (const it of items) {
    if (it.kind !== "assistant" || !it.after || it.note || it.summary) continue;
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

/** Whether a MAIN's item is left out of its chat: said in a report's card already, or only its reading of a report. */
export function leftOut(it: ChatItem): boolean {
  if (it.kind === "assistant") return !!it.after && !it.note;
  return it.kind === "tools" && !!it.after && it.calls.every(readsWorkers);
}
/** `deck-server work result …` and the like, alone on its line and gone well: looks at workers, changes nothing. */
const readsWorkers = (c: ToolCall): boolean => {
  const command = (c.input as { command?: unknown } | null)?.command;
  return c.name === "Bash" && !c.isError && typeof command === "string" && /^\s*\S*deck-server(?:\.exe)?["']?\s+work\s+(?:result|list|task)\b[^;&|<>`$\n]*$/.test(command);
};
/** A call that hands work to a worker. */
export const handsOn = (name: string, input: unknown): boolean => {
  const command = (input as { command?: unknown } | null)?.command;
  return name === "Bash" && typeof command === "string" && /deck-server(?:\.exe)?["']?\s+work\s+(?:start|send)\b/.test(command);
};
