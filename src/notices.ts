/**
 * The notices over the page (#238): what went wrong, and what the app was told of anyway (a finished
 * run, a question, a lost node). Rules only, without the page: what merges, how many stand there, how
 * long. A notice reports and goes; it never answers, confirms or marks anything as read, and what needs
 * the user stays where it is decided. `components/Notices.tsx` draws the list, `App.tsx` raises them.
 */
import type { StateName } from "./theme/icons";

export type NoticeKind = "danger" | "warning" | "success" | "info";

export interface NoticeEvent {
  tone: NoticeKind;
  /** Its sign, where the tone's own says less: a lost link, a question. */
  sign?: StateName;
  /** Who it is about: a run, a node, the command that failed. */
  source: string;
  /** What happened, in a line or two. */
  text: string;
  /** All of it, when `text` is only its beginning. */
  detail?: string;
  /** Equal events have one key and are one card with a count. Left out: the tone, the source and the whole text. */
  key?: string;
  /** What it is about (a pane, a node): `about` takes its cards away once the user is there. */
  of?: string;
  /** The next step of the same thing: takes the old card's place, and is no repetition. */
  next?: boolean;
  action?: { label: string; run: () => void };
}
export interface RaisedNotice extends NoticeEvent { id: number; key: string; count: number; open: boolean; /** What is left of its time, ms. */ left: number }

/** At most so many cards. */
export const MOST = 3;
/** How long a card stays when nobody holds it, ms: what asks for something stays longer. */
export const STAY: Record<NoticeKind, number> = { danger: 12_000, warning: 12_000, success: 7000, info: 7000 };
const WEIGHT: Record<NoticeKind, number> = { danger: 2, warning: 2, success: 1, info: 0 };

const keyOf = (e: NoticeEvent) => e.key ?? JSON.stringify([e.tone, e.source, e.detail ?? e.text]);

/** Pure. The list with one more event: counted on its equal, else a new card; over the limit the least important goes, the oldest first. */
export function raised(list: readonly RaisedNotice[], e: NoticeEvent, id: number): RaisedNotice[] {
  const key = keyOf(e), had = list.find((c) => c.key === key);
  const card: RaisedNotice = { ...e, key, id, count: 1, open: false, left: STAY[e.tone] };
  if (had && !e.next) return list.map((c) => (c === had ? { ...card, id: c.id, open: c.open, count: c.count + 1 } : c));
  const rest = list.filter((c) => c !== had);
  while (rest.length >= MOST) {
    // What the user is reading goes last.
    const rank = (c: RaisedNotice) => WEIGHT[c.tone] + (c.open ? 10 : 0);
    rest.splice(rest.indexOf(rest.reduce((a, b) => (rank(b) < rank(a) ? b : a))), 1);
  }
  return [...rest, card];
}

/** Pure. The list after `ms` more, without those whose time is over; an unfolded card does not age, nor one there is no room for (`away`). */
export const aged = (list: readonly RaisedNotice[], ms: number, away: ReadonlySet<number> = new Set()): RaisedNotice[] =>
  list.map((c) => (c.open || away.has(c.id) ? c : { ...c, left: c.left - ms })).filter((c) => c.left > 0);

/** Longer than this, or of several lines: the card shows the beginning and unfolds the rest. */
const SHORT = 150;
/** Pure. The beginning of a text, and all of it when that is more. */
export function brief(all: string): Pick<NoticeEvent, "text" | "detail"> {
  const first = all.split("\n", 1)[0].trim();
  const text = first.length <= SHORT ? first : `${first.slice(0, SHORT).replace(/\s+\S*$/, "")}…`;
  return { text, detail: text === all ? undefined : all };
}
/** Pure. An error's text as a card: who said it (`pull: …`, `tab.create: …`), the cause, and the whole of it if that is more. */
export function readError(message: string, fallback: string): Pick<NoticeEvent, "source" | "text" | "detail"> {
  const all = message.trim().replace(/^(?:\w*Error|Uncaught): /, "");
  const named = /^(?!https?:|[a-z]:[\\/])([^\s:"'`/\\][^\n:"'`/\\]{0,39}): (?=\S)/i.exec(all);
  const source = named && named[1].split(/\s+/).length <= 4 ? named[1] : fallback;
  const rest = (source === fallback ? all : all.slice(named![0].length)).replace(/^(?:\w*Error: )+/, "");
  return { source, ...brief(rest) };
}

interface BoardIO { show: (list: RaisedNotice[]) => void; later?: (work: () => void, ms: number) => () => void; now?: () => number }
const timer = (work: () => void, ms: number) => { const t = setTimeout(work, ms); return () => clearTimeout(t); };

/** The cards and their one clock. It stands still while anyone holds it: the pointer, the focus, a dialog over them, a window nobody sees. */
export function createNoticeBoard(io: BoardIO) {
  const later = io.later ?? timer, now = io.now ?? Date.now;
  const held = new Set<string>();
  let away: ReadonlySet<number> = new Set();
  let list: RaisedNotice[] = [], id = 0, since = now(), stop: (() => void) | undefined;
  /** Takes the time that went by off the cards, changes them, and sets the clock to the next that ends. */
  function change(to: (l: RaisedNotice[]) => RaisedNotice[]) {
    const at = now(), before = list;
    const was = held.size ? list : aged(list, at - since, away);
    since = at;
    list = to(was);
    wake();
    if (list.length || before.length) io.show(list);
  }
  function wake() {
    stop?.(); stop = undefined;
    const due = list.filter((c) => !c.open && !away.has(c.id)).map((c) => c.left);
    if (due.length && !held.size) stop = later(() => change((l) => l), Math.max(0, Math.min(...due)));
  }
  return {
    raise: (e: NoticeEvent) => change((l) => raised(l, e, ++id)),
    close: (card: number) => change((l) => l.filter((c) => c.id !== card)),
    unfold: (card: number, open: boolean) => change((l) => l.map((c) => (c.id === card ? { ...c, open } : c))),
    /** The user is where these are about. */
    about: (of: string) => { if (list.some((c) => c.of === of)) change((l) => l.filter((c) => c.of !== of)); },
    hold: (who: string, on: boolean) => {
      if (held.has(who) === on) return;
      // The time until now counts by the state until now.
      change((l) => l);
      if (on) held.add(who); else held.delete(who);
      wake();
    },
    /** Those that do not fit now: their time begins, or goes on, when they are seen. */
    away: (ids: readonly number[]) => {
      if (ids.length === away.size && ids.every((x) => away.has(x))) return;
      change((l) => l);
      away = new Set(ids);
      wake();
    },
    stop: () => stop?.(),
  };
}

export interface Box { left: number; right: number; top: number; bottom: number }
/** Where the cards stand, px of the window: `low` ones rest on the lower edge. */
export interface Place extends Box { low: boolean }
/** A column of cards with its gap, the edge beside them, and the height of a card with its text and buttons, px (overlays.css). */
const COLUMN = 346, EDGE = 12, HIGH = 148;

/**
 * Pure. Where the cards may stand. Over a chat or a terminal: under the pane's head, down to what is to be answered
 * there or to the composer, where old lines are. Is too little left (a long question), on the lower edge
 * of the list of runs. On a page without a pane: the lower right, above the key bar.
 * `page`: between the bars, without the dock. `free`: the pane's body without its head, composer and
 * state line. `asks`: the tops of the cards that wait for an answer.
 */
export function placeOf(x: { page: Box; free: Box | null; asks: readonly number[]; side: Box | null }): Place {
  const { page, free, side } = x;
  // Whole columns only: what does not fit is out of sight, not cut.
  const columns = (b: Box): Box => ({ ...b, left: Math.max(b.left, b.right - EDGE - COLUMN * Math.max(1, Math.floor((b.right - b.left - EDGE) / COLUMN))) });
  if (!free) return { ...columns(page), low: true };
  const right = Math.min(free.right, page.right);
  const bottom = Math.min(free.bottom, ...x.asks.map((top) => Math.max(top, free.top)));
  if (bottom - free.top >= HIGH || !side) return { ...columns({ left: free.left, right, top: free.top, bottom }), low: false };
  return { ...columns(side), low: true };
}
