import { For, Show, createEffect, createMemo, createSignal, on, onCleanup, onMount, untrack, type JSX } from "solid-js";
import Reveal from "./Reveal";
import { md } from "../markdown";
import { api, type HarnessRepo, type Tree } from "../api";
import { slashCurrent, slashItems, slashMatches, slashQuery } from "../slash";
import Think from "./Think";
import { codeBody, codeSpans } from "../codespans";
import { maybeSilent, spoken, ChatBuilder, fmtDuration, fmtStep, meterText, parseLine, turnFooters, type Block, LEFT_OUT, readAgent, readUser, withQuotes, written, type ChatItem, type ChatState, type ReplyHead, type ToolCall } from "../transcript";
import { hasMarks, piecesOf, wholeText, withoutMarks, type Elided } from "../elided";
import { blankOf, createReads, isCancelled, joinOf, newestOf, readsOn, type ReadEnd } from "../pages";
import { LatePicture, MdText, PartsProvider, Pieces, blobUrl, type Parts } from "./LeftOut";
import { MODE_LABEL, cliMode, inputHint, menuOf, type CliMenu, type InputHint } from "../dialogue";
import { IMAGE_PASTE_KEY } from "../keys";
import { newUploadId, sizeLabel, splitAttachments, uploadFile } from "../attach";
import { debounceTrailing } from "../events";
import { serverOf } from "../servers";
import AskCard from "./AskCard";
import { MODE_HINT, MODE_TITLE, PERMISSION_MODES, agentStatus, echoesSince, unread, type AgentLive, type Ask } from "../agent";
import { NotConfirmed, heldBy, type NodeStatus } from "../node";
import { nodes } from "../nodeStore";
import type { NodeNote } from "./Orchestrators";
import BackToMain from "./BackToMain";
import AgentsPanel from "./AgentsPanel";
import { daemons, daemonsOpen, pinDaemons, setDaemonsWidth, showDaemons } from "../dock";
import { bodyOf, type Pending, type SentFile } from "../pending";
import { restsOf } from "../confirm";
import { createDelivery, cutOf } from "../delivery";
import { createLastOnly } from "../latest";
import { subAgents } from "../subagents";
import { asides, leftOut, shortOf, standsAlone, told } from "../brief";
import { Brief, GivenReplyCard, ReplyBar, ReportCard, RunActs, Who, type TitleTip, Quote, authorOf, SentFiles } from "./RunReport";
import { actionsOf, afterReply, attemptOf, eventsOf, handedIn, reasonOf, repliesUnder, runsSeen, stillFailed, withReply, type ReplyDraft, type ReplyDrafts, type Reports, type RunDoing, type RunFailures, type ShownReply, headOfReply, isLocal, messageId, quotable, quoteLine, type LocalReply, type ReportReply } from "../reports";
import { lexicon, runState } from "../lexicon";
import type { IconKey } from "../theme/icons";
import { tokenValue } from "../theme/engine";
import { wording } from "../lexicon/copy";
import { ActionCard, Button, type ButtonVariant, CardActions, createTip, cursorAfter, Dialog, FoldIcon, focusSoon, Icon, iconPicture, KeyButton, listenWindowKeys, Notice, Option, RUN_STATE, RunMark, StateIcon } from "../ui";
import { stateOf } from "../orchestra";

/** A permission mode's colour says how much it lets through: the CLI's own names and the engine's. */
const MODE_VARIANT: Record<string, ButtonVariant> = {
  default: "quiet", plan: "secondary", dontAsk: "secondary", "accept-edits": "success", acceptEdits: "success", auto: "success", bypass: "danger", bypassPermissions: "danger",
};

/**
 * Deck's own chat for a pane that runs Claude Code: the conversation is read
 * from the agent's transcript (`~/.claude/projects/<cwd>/<session>.jsonl`),
 * which Claude Code appends to as it works, so nothing is scraped from the
 * terminal. Input goes to the pane through Herdr (`pane.send_text` + Enter).
 * The terminal view stays one click away for everything the transcript does
 * not carry (permission prompts, slash-command menus, the CLI's own UI).
 *
 * A headless pane (`agent`: Claude Code run by `deck-server agent`, see
 * docs/adr/0003-headless-claude.md) has no terminal at all: input, images,
 * interrupt, model and mode go through `deck.agent.*`, and its event stream
 * adds the reply being written and the questions waiting for an answer.
 */
const TAIL_BYTES = 1024 * 1024;
/** The most one step of older history takes of what Deck has already; "from the start" takes more. Not there yet, it is one page. */
const OLDER_BYTES = 1024 * 1024;

/**
 * Unsent input per pane. One ChatView is reused across tabs (only its props
 * change) and is unmounted when a terminal pane is shown, so each pane's draft
 * and pasted-image thumbnails live here and come back when its tab is selected.
 */
const drafts = new Map<string, { text: string; pasted: string[] }>();
/**
 * What each chat's input answers instead of its own run (src/reports.ts), the
 * chats whose answer is on its way, and the chat whose answer just arrived.
 * Kept here like the drafts: the answer goes on while another tab is shown.
 */
const [replies, setReplies] = createSignal<ReplyDrafts>({});
/**
 * The sent message each chat's input is changing (headless): which one, where
 * the conversation goes back to (`at`, null = it was the first message), in
 * which session, what it answered, and what the input held before.
 */
interface Edit { key: string; at: string | null; session: string; reply?: ReplyHead; before: { text: string; pasted: string[]; reply?: ReplyDraft } }
const [edits, setEdits] = createSignal<Readonly<Record<string, Edit>>>({});
const [replying, setReplying] = createSignal<ReadonlySet<string>>(new Set());
const [delivered, setDelivered] = createSignal<{ pane: string } | null>(null);
/** What the server last said about each chat's reports, so a tab switched back shows its titles at once. */
const knownReports = new Map<string, Reports>();
/** The messages of every chat that its transcript does not show yet; they go on while another tab is shown. */
const delivery = createDelivery({ command: api.command, agent: nodes.agentOf, server: (pane) => nodes.statusOf(serverOf(pane))?.epoch ?? undefined, fate: api.nodeFate });
/**
 * Files attached for the next message, per pane (src/attach.ts). Module-level
 * so an upload keeps reporting into its own pane while another tab is shown.
 */
/** `held`: it belongs to what the input held before an edit, and waits there (still going up, maybe). */
type Attachment = SentFile & { held?: true };
const [attachments, setAttachments] = createSignal<Record<string, Attachment[]>>({});
const patchAttachment = (pane: string, id: string, patch: Partial<Attachment>) =>
  setAttachments((m) => ({ ...m, [pane]: (m[pane] ?? []).map((a) => (a.id === id ? { ...a, ...patch } : a)) }));
const dropAttachment = (pane: string, id: string) => setAttachments((m) => ({ ...m, [pane]: (m[pane] ?? []).filter((a) => a.id !== id) }));
/** The Rust side follows one transcript: the one asked for last, whichever answer comes first. */
const followTranscript = createLastOnly((at: { id: string; server: string } | null) => api.transcriptWatch(at?.id ?? null, at?.server));
const IMAGE_TYPES = ["image/png", "image/jpeg", "image/gif", "image/webp"];

/**
 * Chats already read, by session id. Showing the same session again (the
 * chat remounted, a tab switched back, or the id briefly unknown while the
 * live link reconnects) continues from here instead of emptying the chat and
 * reading the transcript again, which on a remote server takes a moment and
 * made the history blink. A few recent ones are kept; their images' blob:
 * URLs go with them.
 */
interface Folded { /** Its session; empty: none. */ id: string; builder: ChatBuilder; offset: number; truncated: boolean; blobs: string[];
  /** Byte offset of the oldest line shown (0: the transcript's start) and every block read, to fold again with older ones in front. */
  start: number; blocks: Block[];
  /** What a page left out and was loaded since, by its place. */
  parts: Map<number, string>; pictures: Map<number, Promise<string>>;
  /** Goes up when all of it is dropped (another file, a gap): what was asked for before that does not fit any more. */
  turn: number; fills: number }
const newFolded = (id = ""): Folded => ({ id, builder: new ChatBuilder(), offset: 0, truncated: false, blobs: [], start: 0, blocks: [], parts: new Map(), pictures: new Map(), turn: 0, fills: 0 });
/** Nothing of it is shown any more. */
function emptied(f: Folded): void {
  for (const u of f.blobs) URL.revokeObjectURL(u);
  Object.assign(f, newFolded(f.id), { turn: f.turn + 1 });
}
const folded = new Map<string, Folded>();
const KEEP_CHATS = 8;
function foldedChat(id: string): Folded {
  const f = folded.get(id) ?? newFolded(id);
  folded.delete(id);
  folded.set(id, f); // most recent last
  for (const [old, o] of folded) {
    if (folded.size <= KEEP_CHATS) break;
    folded.delete(old);
    for (const u of o.blobs) URL.revokeObjectURL(u);
  }
  return f;
}

/** The image shown full-size over the chat (one per window). */
const [zoom, setZoom] = createSignal<string | null>(null);

/** `23:54` today, `17.11 23:54` on another day. */
/** The zone and the locale are asked once a minute, not once a message: a long chat has a thousand times to write. */
let hhmm: { of: Intl.DateTimeFormat; at: number } | undefined;
const clock = (ts: number) => {
  if (!ts) return "";
  const d = new Date(ts), now = Date.now();
  if (!hhmm || Math.abs(now - hhmm.at) > 60_000) hhmm = { of: new Intl.DateTimeFormat([], { hour: "2-digit", minute: "2-digit", hourCycle: "h23" }), at: now };
  const t = hhmm.of.format(d);
  return d.toDateString() === new Date().toDateString() ? t : `${String(d.getDate()).padStart(2, "0")}.${String(d.getMonth() + 1).padStart(2, "0")} ${t}`;
};

export default function ChatView(p: { paneId: string; sessionId: string; tree?: Tree; outputTick?: number; harness?: HarnessRepo[]; onTerminal?: () => void; agent?: () => AgentLive | undefined;
  /** Name of the server (machine) the session runs on. */
  machine?: string;
  /** The 5-hour use (percent) of the active account of that machine, as the server last said. */
  fiveHourPct?: number | null;
  /** Headless: the sign-in card, when the session's machine has no usable Claude login. */
  signIn?: () => JSX.Element | null;
  /** Headless: what the sessions this one started (at any depth) wait on, to be answered here. */
  crewAsks?: () => { paneId: string; name: string; asks: Ask[]; away: boolean }[];
  /** Headless: its node's state, and the mark when what is shown is not the newest. */
  node?: () => NodeStatus | undefined;
  mark?: () => NodeNote | null;
  /** Go to a run's tab (OPEN RUN under its report). */
  onOpenRun?: (paneId: string) => void;
  /** A run was closed or brought back from its report. */
  onRunsChanged?: () => void;
  /** A run is being brought back on this chat's server: its new tab is not a new chat. */
  onRestoring?: (server: string, on: boolean) => void }) {
  const headless = () => !!p.agent;
  const live = () => p.agent?.();
  const signs = createMemo(logSigns);
  // The chat is folded incrementally: only new transcript blocks are pushed,
  // and only touched items come back as new objects (the keyed <For> below
  // re-renders just those). Nothing keeps the raw blocks around.
  let cur: Folded = newFolded();
  const [chat, setChat] = createSignal<ChatState>({ items: [], title: null, pendingTools: 0, taskNotes: [] });
  // Pasted images arrive as base64 inside the transcript; they are turned into
  // blob: URLs once and the base64 is dropped, so a long session with many
  // screenshots does not keep megabytes of text alive twice (block + DOM).
  const toBlob = (src: string): string => {
    if (hasMarks(src)) return src;
    const m = /^data:([^;,]+);base64,(.*)$/s.exec(src);
    const url = m && blobUrl(m[2], m[1]);
    if (!url) return src;
    cur.blobs.push(url);
    return url;
  };
  const blocksOf = (lines: string[]): Block[] => {
    const out = lines.flatMap(parseLine);
    for (const b of out) if (b.kind === "user" && b.images.length) b.images = b.images.map(toBlob);
    return out;
  };
  const ingest = (fresh: Block[]) => {
    cur.builder.push(fresh);
    for (const b of fresh) cur.blocks.push(b);
    setChat(cur.builder.state());
  };
  /** Folds all of it again: something came in front of, or in place of, what was there. It does not slide in. */
  const refold = (f: Folded) => {
    f.builder = new ChatBuilder();
    f.builder.push(f.blocks);
    calm = true;
    const button = document.activeElement?.closest(".msg-reply");
    const focused = button && scroller?.contains(button) ? button.getAttribute("data-message") : null;
    setChat(f.builder.state());
    // Every message is drawn anew: the keyboard goes on from the same button.
    if (focused) [...scroller.querySelectorAll<HTMLElement>(".msg-reply")].find((b) => b.dataset.message === focused)?.focus({ preventScroll: true });
    requestAnimationFrame(() => { calm = false; });
  };
  const parts: Parts = {
    known: (e) => cur.parts.get(e.offset),
    text: async (e) => {
      const f = cur;
      const had = f.parts.get(e.offset);
      if (had !== undefined) return had;
      const text = await api.transcriptPart(p.sessionId, e, serverOf(p.paneId));
      f.parts.set(e.offset, text);
      return text;
    },
    picture: (e, type) => {
      const f = cur;
      const had = f.pictures.get(e.offset);
      if (had) return had;
      const got = api.transcriptPart(p.sessionId, e, serverOf(p.paneId)).then((text) => {
        const url = blobUrl(text.replace(/^data:[^,]*,/, ""), type);
        if (!url) throw new Error(wording.comms.leftOut.notPicture);
        f.blobs.push(url);
        return url;
      });
      f.pictures.set(e.offset, got);
      got.catch(() => f.pictures.delete(e.offset));
      return got;
    },
    grow: (at, change) => {
      const end = atBottom(), height = scroller.scrollHeight;
      const above = !!at && at.getBoundingClientRect().bottom < scroller.getBoundingClientRect().top;
      change();
      if (end) { toEnd(); followEnd(); }
      // (Not every webview keeps the place by itself.)
      else if (above && !CSS.supports("overflow-anchor", "auto")) scroller.scrollTop += scroller.scrollHeight - height;
    },
    line: async (e) => {
      const f = cur, turn = f.turn;
      const line = await api.transcriptPart(p.sessionId, e, serverOf(p.paneId));
      if (disposed || f !== cur || turn !== f.turn) return;
      const at = f.blocks.findIndex((b) => b.kind === "system" && b.uuid === `line:${e.offset}`);
      if (at < 0) return;
      f.blocks.splice(at, 1, ...blocksOf([line]));
      refold(f);
    },
  };
  const [error, setError] = createSignal<string | null>(null);
  /** The chat an action began in is still the one shown: only then its late end is said here. */
  const onScreen = (pane: string) => !disposed && pane === p.paneId;
  const failIn = (pane: string, why: string) => { if (onScreen(pane)) setError(why); };
  /** Why the history could not be read; gone with the next read that succeeds. */
  const [readError, setReadError] = createSignal<string | null>(null);
  // Sent, not in the transcript yet: shown at once, dimmed, with where it is.
  const pend = createMemo(() => delivery.of(p.paneId));
  createEffect(on(() => chat().items, (items) => delivery.read(p.paneId, items, (uuid) => cur.builder.has(uuid))));
  createEffect<{ pane: string; n: number }>((was) => {
    const a = live(), pane = p.paneId, n = a?.echo.n ?? 0;
    if (a && was.pane === pane && n !== was.n) {
      const echoes = echoesSince(a, was.n);
      untrack(() => delivery.heard(pane, echoes));
    }
    return { pane, n };
  }, untrack(() => ({ pane: p.paneId, n: live()?.echo.n ?? 0 })));
  const [truncated, setTruncated] = createSignal(false);
  // The transcript has been read once for the session shown (until then the
  // live reply is not shown on its own, without the history above it).
  const [loaded, setLoaded] = createSignal(false);
  /** ... and that succeeded: a chat without messages has none. */
  const [wasRead, setWasRead] = createSignal(false);
  const [draft, setDraft] = createSignal(drafts.get(p.paneId)?.text ?? "");
  const [atBottom, setAtBottom] = createSignal(true);
  let scroller!: HTMLDivElement;
  let head!: HTMLDivElement;
  let input!: HTMLTextAreaElement;
  let disposed = false;

  // `※ 13s · done 23:54` after each answered turn; the open turn gets its footer once the agent stops.
  const editing = () => edits()[p.paneId];
  const setEditing = (e: Edit | null) => { setBarNote(""); setEdits(({ [p.paneId]: _, ...rest }) => (e ? { ...rest, [p.paneId]: e } : rest)); };
  /** Why what the user just asked of the input is not done, said over it. */
  const [barNote, setBarNote] = createSignal<"" | "replyBusy" | "replyMoved">("");
  // Sent an edit: the edited message and what followed it are hidden until
  // the transcript has the new branch (the builder drops the old one then).
  const cut = createMemo<{ pane: string; key: string | null }>((was) => ({ pane: p.paneId, key: cutOf(pend(), chat().items, was.pane === p.paneId ? was.key : null) }),
    { pane: "", key: null }, { equals: (a, b) => a.pane === b.pane && a.key === b.key });
  const shown = createMemo(() => {
    const items = chat().items;
    const k = cut().key;
    const at = k ? items.findIndex((it) => it.key === k) : -1;
    return at < 0 ? items : items.slice(0, at);
  });
  createEffect(on(() => p.paneId, () => setBarNote(""), { defer: true }));

  // Reports of the runs this chat started (ADR 0012): the server says which
  // run is behind each one, what it is called now and whether it is still
  // open. Asked again when a report comes, when the tree changes (a run was
  // renamed, closed, restored, restarted) and after what is done here.
  const isMain = () => !!p.tree?.roles?.some((r) => r.pane_id === p.paneId && r.main);
  const events = createMemo(() => (headless() ? eventsOf(chat().items) : []), [], { equals: (a, b) => a.length === b.length && a.every((x, i) => x === b[i]) });
  // Its messages that tell of work handed on: the server is asked which runs got it.
  const handing = createMemo(() => (headless() ? chat().items.filter((it) => it.kind === "assistant" && it.handed).length : 0));
  const feed = () => isMain() || events().length > 0 || handed().size > 0;
  const [reports, setReports] = createSignal<Reports>(knownReports.get(p.paneId) ?? {});
  const report = (event: string | undefined) => (event ? reports()[event] : undefined);
  /** The user's answers to reports, by the item they stand under. */
  let drawn = { pane: p.paneId, replies: new Map<string, ShownReply>() };
  const given = createMemo(() => {
    if (drawn.pane !== p.paneId) drawn = { pane: p.paneId, replies: new Map() };
    return repliesUnder(chat().items, reports(), drawn.replies);
  });
  // A MAIN's chat holds only the short part of what is said (src/brief.ts).
  const said = createMemo(() => (isMain() ? asides(chat().items) : new Map<string, string>()));
  // ... and per task two messages: that it was handed on, and its result.
  const hidden = createMemo(() => (isMain() ? leftOut(chat().items, reports()) : new Set<string>()));
  /** Runs that were given work, by the message that tells of it: their actions stand there before any report. */
  const handed = createMemo(() => handedIn(chat().items, reports(), hidden()));
  const handedBy = (key: string): string[] => handed().get(key) ?? [];
  const readReports = async () => {
    const pane = p.paneId, ids = events();
    if (!ids.length && !handing()) return;
    try {
      const got = await api.reports(pane, ids, p.sessionId);
      knownReports.set(pane, got);
      if (!disposed && pane === p.paneId) { setReports(got); setRunError((m) => stillFailed(m, got)); }
    } catch { /* an older server, or no link: the last answer stays, without one there are no actions */ }
  };
  const readReportsSoon = debounceTrailing(() => { void readReports(); }, 200);
  onCleanup(() => readReportsSoon.cancel());
  createEffect(on(() => p.paneId, (pane) => setReports(knownReports.get(pane) ?? {}), { defer: true }));
  /** The runs this chat started, as the tree has them: what the server says of them changes with these, not with every other session. */
  const mine = createMemo(() => {
    const t = p.tree;
    if (!t || (!events().length && !handing())) return "";
    return runsSeen(t, p.paneId, reports());
  });
  createEffect(on(() => [events(), handing(), mine()], () => readReportsSoon()));

  /** What is being done with a run, and why the last action on it failed; by the run, so every report of it shows it. */
  const [runBusy, setRunBusy] = createSignal<Readonly<Record<string, RunDoing>>>({});
  const [runError, setRunError] = createSignal<RunFailures>({});
  const [stopAsk, setStopAsk] = createSignal<{ pane: string; event: string; title: string } | null>(null);
  const onRun = async (event: string, doing: RunDoing, work: () => Promise<void>) => {
    const run = report(event)?.run;
    if (!run || runBusy()[run]) return;
    setRunBusy((m) => ({ ...m, [run]: doing }));
    setRunError(({ [run]: _, ...rest }) => rest);
    try { await work(); } catch (e) { setRunError((m) => ({ ...m, [run]: { doing, why: reasonOf(e) } })); }
    await readReports();
    p.onRunsChanged?.();
    setRunBusy(({ [run]: _, ...rest }) => rest);
  };
  const closeRun = async (pane: string, event: string, stop = false) => {
    let working: string | null = null;
    const title = report(event)?.title ?? "";
    await onRun(event, "closing", async () => {
      const r = await api.runClose(pane, event, stop);
      if (r.state === "working") working = r.title ?? title;
    });
    if (working !== null && onScreen(pane)) setStopAsk({ pane, event, title: working });
  };
  /** The chat came on screen in place of another. (The prop itself is told again at every refresh of the tree.) */
  const cameTo = createMemo(() => p.paneId);
  createEffect(on(cameTo, () => setStopAsk(null), { defer: true }));
  const restoreRun = (event: string) => onRun(event, "restoring", async () => {
    const pane = p.paneId;
    p.onRestoring?.(serverOf(pane), true);
    try {
      await api.runRestore(pane, event);
      // Its host may still be starting when the server answers.
      for (let n = 0; n < 20 && !disposed && pane === p.paneId; n++) {
        await readReports();
        if (report(event)?.state === "open") break;
        await new Promise((r) => setTimeout(r, 1500));
      }
    } finally { p.onRestoring?.(serverOf(pane), false); }
  });

  // Answering one report: the input stays the same, what it sends goes to the report's run.
  const replyTo = () => replies()[p.paneId];
  const replySending = () => replying().has(p.paneId);
  /** The words of a sent message that is being changed are not thrown away for an answer. */
  const freeToReply = () => {
    if (editing()) setBarNote("replyBusy");
    return !editing() && !replySending();
  };
  /** The answer to a message of this chat: what it quotes is taken now, whatever comes or is loaded later. */
  const startLocal = (it: ChatItem) => {
    if (!quotable(it) || !freeToReply()) return;
    const d: LocalReply = { message: messageId(it), session: cur.id || p.sessionId, by: it.kind, at: it.ts, quote: withQuotes(withoutMarks(it.text)).filter((x) => typeof x === "string").join("") || "…", ...(hasMarks(it.text) ? { raw: it.text } : {}) };
    setReplies((all) => withReply(all, p.paneId, d));
    if (d.raw) void loadQuote(p.paneId, d);
    input.focus();
  };
  /** All of a quoted message that is not here yet; none of it is sent before. */
  const loadQuote = async (pane: string, from: LocalReply) => {
    const d = { ...from, error: undefined };
    setReplies((all) => (all[pane] === from ? withReply(all, pane, d) : all));
    let next: LocalReply;
    try {
      const whole = await wholeText(d.raw ?? "", parts.text);
      next = { ...d, raw: undefined, quote: d.by === "user" ? readUser(whole).text : readAgent(whole) };
    } catch (e) { next = { ...d, error: wording.comms.replyNotRead(String(e)) }; }
    setReplies((all) => (all[pane] === d ? withReply(all, pane, next) : all));
  };
  /** Whether it can go now; if not, the bar says why. An answer goes to the session of its message only. */
  const localReady = (d: LocalReply): boolean => {
    if (d.session !== p.sessionId) { setReplies((all) => withReply(all, p.paneId, { ...d, error: wording.comms.replyMoved })); return false; }
    if (d.raw && d.error) void loadQuote(p.paneId, d);
    return !d.raw;
  };
  // (A memo, like `here`: every message has the button, only another word draws them again.)
  const replyLabel = createMemo(() => (isMain() ? wording.comms.replyMain : events().length || handed().size ? wording.comms.replyHere : wording.comms.reply));
  const startReply = (event: string, quote: string, own: boolean) => {
    if (!actionsOf(report(event)).reply || !freeToReply()) return;
    setReplies((all) => withReply(all, p.paneId, { event, quote, own }));
    input.focus();
  };
  const dropReply = () => { if (!replySending()) setReplies((all) => withReply(all, p.paneId, null)); input.focus(); };
  const sendReply = async (to: ReportReply, body: { text: string; images: unknown[] }, sent: Attachment[]) => {
    const pane = p.paneId;
    const known = report(to.event);
    const tried = attemptOf(to, JSON.stringify(body), () => `r${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`);
    const draft: ReportReply = { ...to, tried, error: undefined };
    setReplies((all) => withReply(all, pane, draft));
    if (known?.state === "closed") { setReplies((all) => afterReply(all, pane, draft, wording.comms.replyClosed(known.title))); return; }
    setReplying((s) => new Set(s).add(pane));
    let went = false;
    try {
      await api.reportReply(pane, { event: to.event, ...body, ...(to.own ? { quote: to.quote } : {}), reply_id: tried.id });
      went = true;
      setReplies((all) => afterReply(all, pane, draft));
      setAttachments((m) => ({ ...m, [pane]: (m[pane] ?? []).filter((a) => !sent.includes(a)) }));
      drafts.delete(pane);
      setDelivered({ pane });
    } catch (e) {
      setReplies((all) => afterReply(all, pane, draft, reasonOf(e)));
    } finally {
      setReplying((s) => { const n = new Set(s); n.delete(pane); return n; });
      await readReports();
      // The answer stands at the end of the chat now: the user sees it there.
      if (went && pane === p.paneId && !disposed) queueMicrotask(toEnd);
    }
  };
  createEffect(on(delivered, (d) => {
    if (d?.pane !== p.paneId) return;
    setDraft(""); setPasted([]); setError(null); histAt = -1; histDraft = "";
    input.style.height = "";
  }, { defer: true }));
  const eventOf = (d: ReplyDraft) => (isLocal(d) ? undefined : d.event);
  /** What a message on its way quotes. */
  const quoteIn = (m: Pending): ReplyHead | undefined => (m.edit ? m.edit.reply : m.reply && headOfReply(m.reply));
  const titleTip = createTip<string>();
  /** The row of actions for a message about the report `event`; `words`: the owner's own message, quoted instead of the report; `named`: one of several runs under it. */
  const acts = (event: string, words?: string, named = () => false) => (
    <Show when={report(event)}>{(r) => (
      <RunActs report={r()} name={named() ? r().title : undefined} busy={runBusy()[r().run]} error={runError()[r().run]?.why} on={{
        onReply: () => startReply(event, words !== undefined ? withoutMarks(words) : (told(r().text ?? "").text.trim() || wording.comms.report[r().type]), words !== undefined),
        onOpen: () => { const id = r().pane_id; if (id) p.onOpenRun?.(id); },
        onClose: () => void closeRun(p.paneId, event),
        onRestore: () => void restoreRun(event),
      }} />
    )}</Show>
  );
  const footers = createMemo(() => turnFooters(shown()));
  // The meter after a turn (ADR 0007): context used / window on every turn;
  // the plan's 5-hour use on the last one (live, or the server's figure).
  const lastFooter = createMemo(() => Math.max(-1, ...footers().keys()));
  const meterOf = (ctx: number | undefined, index: number): string => {
    const a = live();
    const model = a?.model ?? "";
    const window = a?.meter.contextWindow ?? (headless() ? (model.includes("[1m]") ? 1_000_000 : 200_000) : null);
    const five = index === lastFooter() ? (a?.meter.fiveHourPct ?? p.fiveHourPct ?? null) : null;
    return meterText(ctx, window, five);
  };
  const pane = () => p.tree?.panes.find((x) => x.pane_id === p.paneId);
  /** What an answer to this chat's own run goes to. */
  const here = createMemo(() => (isMain() ? "MAIN" : chat().title ?? pane()?.label ?? pane()?.title ?? "CLAUDE"));
  const status = () => {
    const a = live();
    if (a) return agentStatus(a);
    return p.tree?.agents.find((a) => a.pane_id === p.paneId)?.agent_status ?? pane()?.agent_status ?? "unknown";
  };
  const header = () => {
    const x = pane();
    if (!x) return { title: p.paneId, where: "" };
    const who = [headless() ? "CLAUDE" : (x.display_agent ?? x.agent ?? "CLAUDE").toUpperCase(), chat().title ?? x.label ?? x.title].filter(Boolean).join(" · ");
    const ws = p.tree?.workspaces.find((w) => w.workspace_id === x.workspace_id)?.label ?? x.workspace_id;
    return { title: who, where: `${ws} · ${x.cwd ?? ""}` };
  };

  /** Read what the transcript has past `offset` (or its newest page on first load). */
  /** Its server answers. (Without it the node's own state is what is said, not that a read failed.) */
  const answers = createMemo(() => heldBy(p.node?.(), false) === null);
  const readFailed = (e: unknown) => setReadError(reads.up() || !cur.offset ? String(e) : null);
  const readOn = async (id: string): Promise<ReadEnd> => {
    const f = cur;
    try {
      for (let on = true; on;) {
        const from = f.offset || undefined;
        const chunk = await api.transcriptRead(id, from, from ? undefined : TAIL_BYTES, serverOf(p.paneId));
        if (disposed || chunk.session_id !== p.sessionId || f !== cur) return "left";
        const shown = { start: f.start, end: f.offset };
        const join = joinOf(shown, chunk);
        on = readsOn(shown, chunk);
        if (join === "replace") {
          if (shown.end) { emptied(f); known.clear(); setAtBottom(true); }
          f.start = chunk.start; f.offset = chunk.end; f.truncated = chunk.start > 0;
          setTruncated(f.truncated);
          f.blocks = blocksOf(chunk.lines);
          refold(f);
        } else if (join === "append") {
          f.offset = chunk.end;
          const fresh = blocksOf(chunk.lines);
          if (fresh.length) ingest(fresh);
        }
        setWasRead(true); setLoaded(true);
        setReadError(null);
      }
    } catch (e) {
      if (disposed || f !== cur || isCancelled(e)) return "left";
      readFailed(e); setLoaded(true);
      fillUp();
      return "failed";
    }
    fillUp();
    return "ok";
  };
  const reads = createReads({
    // A headless session that has not said anything yet has no id or transcript.
    // While another chat comes on screen `cur` is still the one before: the new one is read once it is there.
    on: () => (p.sessionId && cur.id === p.sessionId ? cur.id : ""),
    read: readOn,
  }, untrack(answers));
  onCleanup(() => reads.stop());
  /** The last answer as the node's record names it. It comes by another stream than the chat, and may be there first. */
  const newest = createMemo(() => {
    return newestOf(headless() ? nodes.recordOf(p.paneId) : undefined, p.sessionId, loaded());
  });
  createEffect(on(newest, (id) => { if (id) reads.names(() => cur.builder.hasReply(id)); }));
  /** One page may not fill the window, and what does not scroll cannot ask for more: read back until it does (or it has been enough). */
  const fillUp = () => requestAnimationFrame(() => {
    if (!disposed && truncated() && cur.fills < 6 && scroller.scrollHeight <= scroller.clientHeight + 40) { cur.fills++; void loadOlder().then(fillUp); }
  });

  onMount(() => {
    let unlisten: (() => void) | null = null;
    api.onTranscript((e) => { if (e.session_id === p.sessionId && e.len !== cur.offset) void reads.pull(); }).then((u) => { if (disposed) u(); else unlisten = u; });
    onCleanup(() => { disposed = true; if (headless()) nodes.showChat(null); unlisten?.(); followTranscript(null).catch(() => {}); });
  });
  /** The Rust side does not follow it: its server was not there. */
  let unwatched = false;
  const watch = (id: string) => {
    unwatched = false;
    followTranscript({ id, server: serverOf(p.paneId) }).catch((e) => { if (!disposed && id === p.sessionId) { unwatched = true; readFailed(e); } });
  };
  createEffect(on(answers, (up) => {
    if (up) {
      setReadError(null);
      if (unwatched && p.sessionId) watch(p.sessionId);
    }
    reads.link(up);
  }));
  // New Claude messages slide in; what is already there when a chat is shown
  // (its history, a cached chat) does not. The reply that was streamed live
  // has already appeared, so its transcript copy takes its place quietly.
  let calm = true;
  const known = new Set<string>();
  let streamedHeads: string[] = [];
  const enters = (it: ChatItem): boolean => {
    const fresh = !known.has(it.key);
    known.add(it.key);
    if (calm || !fresh || (it.kind !== "assistant" && it.kind !== "tools" && it.kind !== "report")) return false;
    if (it.kind === "assistant") { const text = it.text.trim(); if (streamedHeads.some((h) => h && text.startsWith(h))) return false; }
    return true;
  };
  let shownPane = "";
  // Compared by value: `p.sessionId` is asked anew at every event of any
  // session, and what follows reads and draws the whole chat again.
  const which = createMemo(() => [p.sessionId, p.paneId] as const, undefined, { equals: (a, b) => a[0] === b[0] && a[1] === b[1] });
  createEffect(on(which, ([id, pane]) => {
    // Its stream first, then its history: what comes in between is in one of them, what is in both is left out by its id.
    if (headless()) nodes.showChat(pane);
    // A headless pane's id drops to "" for a moment while its live link
    // reconnects; that is still the same conversation, so it stays on screen.
    if (!id && pane === shownPane && cur.offset > 0) return;
    shownPane = pane;
    cur = id ? foldedChat(id) : newFolded();
    calm = true; known.clear();
    // A chat opens at its end, wherever the one before it was scrolled to.
    setAtBottom(true);
    followEnd();
    setChat(cur.builder.state()); setTruncated(cur.truncated); setLoaded(cur.offset > 0); setWasRead(cur.offset > 0); setError(null); setReadError(null);
    if (id) watch(id);
    void reads.pull().then(() => requestAnimationFrame(() => { calm = false; }));
  }));

  // Follow new messages unless the user scrolled up to read.
  // Only a move up stops the following: content that grows under a chat at its
  // end also leaves a distance to the end, and that is not the user's doing.
  let lastTop = 0;
  const toEnd = () => { scroller.scrollTop = scroller.scrollHeight; lastTop = scroller.scrollTop; setAtBottom(true); };
  let followUntil = 0, following = 0;
  /** To the end now and for a moment longer: images load and messages slide open after they are added. */
  const followEnd = () => {
    if (!atBottom()) return;
    followUntil = performance.now() + 700;
    queueMicrotask(() => { if (!disposed && atBottom()) toEnd(); });
    if (following) return;
    const step = () => {
      following = 0;
      if (disposed || !atBottom()) return;
      toEnd();
      if (performance.now() < followUntil) following = requestAnimationFrame(step);
    };
    following = requestAnimationFrame(step);
  };
  const onScroll = () => {
    const top = scroller.scrollTop;
    if (scroller.scrollHeight - top - scroller.clientHeight < 24) setAtBottom(true);
    else if (top < lastTop - 1) setAtBottom(false);
    lastTop = top;
    if (scroller.scrollTop < 150 && truncated() && !older()) void loadOlder();
  };

  // History above what is shown: read from the transcript (Deck keeps a local
  // copy, so mostly from disk) a step at a time, or all of it down to the
  // session's first message, from before any context compaction too.
  const [older, setOlder] = createSignal<"" | "step" | "all">("");
  const loadOlder = async (all = false) => {
    const f = cur;
    const id = f.id;
    if (older() || !f.truncated || !id || id !== p.sessionId || !loaded()) return;
    setOlder(all ? "all" : "step");
    let turn = f.turn;
    let got: Block[] = [], start = f.start;
    const stale = () => disposed || f !== cur || turn !== f.turn;
    try {
      while (start > 0) {
        const chunk = await api.transcriptReadBefore(id, start, all ? 4 * OLDER_BYTES : OLDER_BYTES, serverOf(p.paneId));
        if (stale()) return;
        if (chunk.reset) {
          // Another file under this id: what is shown is none of it.
          emptied(f);
          turn = f.turn;
          f.offset = chunk.end; f.blocks = blocksOf(chunk.lines);
          start = chunk.start; got = [];
          setAtBottom(true);
          break;
        }
        const blocks = blocksOf(chunk.lines);
        got = blocks.concat(got);
        if (chunk.start >= start) break;
        start = chunk.start;
        if (!all && got.length) break;
      }
      setReadError(null);
    } catch (e) {
      // (Asked for by hand, it is answered.)
      if (!stale() && !isCancelled(e)) { if (all) setReadError(String(e)); else readFailed(e); }
    } finally {
      // What was read before a failure stays.
      if (!stale()) {
        f.start = start;
        f.truncated = start > 0;
        const height = scroller.scrollHeight, top = scroller.scrollTop;
        f.blocks = got.concat(f.blocks);
        if (all) setAtBottom(false);
        // History read from above is already there, it does not slide in: dozens
        // of messages animating at once off screen were left blank (opacity 0).
        refold(f);
        setTruncated(f.truncated);
        // A step keeps the message being read in place; "from the start" goes there.
        scroller.scrollTop = all ? 0 : scroller.scrollHeight - height + top;
      }
      setOlder("");
    }
  };
  createEffect(on(() => [chat(), streaming(), pend(), questionKeys(), reports(), error(), readError()], () => followEnd()));

  const retry = (m: Pending) => { if (delivery.retry({ pane: p.paneId, session: p.sessionId }, m.id) === "moved") setError(wording.comms.replyMoved); };
  /** The agent is at rest and its transcript read, and messages were handed over that nobody says anything of. */
  const waitsFor = createMemo(() => {
    const rests = headless() && restsOf({ agent: live(), answers: answers(), loaded: loaded(), failed: !!readError() });
    return rests && delivery.waits(p.paneId) ? p.paneId : "";
  });
  createEffect(on(waitsFor, (pane) => { if (pane) onCleanup(delivery.confirm(pane, () => reads.done())); }));
  /** A sent message into the input, to be changed and sent again in its place. */
  const startEdit = async (it: ChatItem) => {
    if (it.kind !== "user" || it.at === undefined) return;
    if (replySending()) return;
    const pane = p.paneId;
    const session = cur.id || p.sessionId;
    let was: { text: string; reply?: ReplyHead } = it;
    // (Its quote and its files may stand in what was left out.)
    if (hasMarks(it.text)) try { was = { reply: it.reply, ...readUser(await wholeText(it.text, parts.text)) }; } catch (e) { failIn(pane, String(e)); return; }
    if (disposed || pane !== p.paneId || replySending()) return;
    // Files put to the edit that is left now are not this one's.
    if (editing()) setAttachments((m) => ({ ...m, [p.paneId]: (m[p.paneId] ?? []).filter((a) => a.held) }));
    setEditing({ key: it.key, at: it.at, session, reply: was.reply, before: editing()?.before ?? setAside(replyTo()) });
    setPasted([]);
    setReplies((all) => withReply(all, p.paneId, null));
    setDraft(was.text);
    queueMicrotask(() => { grow(); input.focus(); input.setSelectionRange(input.value.length, input.value.length); });
  };
  const cancelEdit = () => {
    const e = editing();
    if (!e) return;
    leaveEdit(e);
  };
  /** What the input holds, put away for an edit: none of it goes with that. */
  const setAside = (reply?: ReplyDraft): Edit["before"] => {
    setAttachments((m) => ({ ...m, [p.paneId]: (m[p.paneId] ?? []).map((a) => ({ ...a, held: true as const })) }));
    return { text: draft(), pasted: pasted(), reply };
  };
  /** The input holds again what it held before the edit. */
  const leaveEdit = (e: Edit) => {
    setEditing(null);
    setDraft(e.before.text);
    setPasted(e.before.pasted);
    setAttachments((m) => ({ ...m, [p.paneId]: (m[p.paneId] ?? []).flatMap(({ held, ...a }) => (held ? [a] : [])) }));
    const back = e.before.reply;
    setReplies((all) => withReply(all, p.paneId, back ?? null));
    // (Its quote may have been on its way when the edit began.)
    if (isLocal(back) && back.raw && !back.error) void loadQuote(p.paneId, back);
    queueMicrotask(grow);
  };
  /** The user saw that it arrived, or does not want it any more. */
  const drop = (m: Pending) => { delivery.takeBack(p.paneId, m.id); };
  /** Those that wait for the user's word stand at the input, the others at the end of the chat. */
  const doubtful = createMemo(() => pend().filter((m) => m.state === "unsure"));
  const onTheWay = createMemo(() => pend().filter((m) => m.state !== "unsure"));
  /** It answers or replaces one message, and the input already does so with another. */
  const inputTaken = (m: Pending) => !!(m.edit || m.reply) && !!(editing() || replyTo());
  /** A failed message back into the input, with its pictures and files; an edit goes on as one. */
  const unsend = (of: Pending) => {
    const m = inputTaken(of) ? undefined : delivery.takeBack(p.paneId, of.id);
    if (!m) return;
    if (m.edit) setEditing({ ...m.edit, session: m.session ?? p.sessionId, before: setAside() });
    if (m.reply) setReplies((all) => withReply(all, p.paneId, m.reply!));
    if (m.edit) setDraft(m.text); else setDraft(draft() ? `${m.text}\n${draft()}` : m.text);
    setPasted((l) => (m.edit ? m.images : [...m.images, ...l]));
    setAttachments((all) => ({ ...all, [p.paneId]: [...(m.attached ?? []), ...(all[p.paneId] ?? [])] }));
    queueMicrotask(() => { grow(); input.focus(); });
  };
  /** What Enter and the SEND button both check: something to send. */
  const canSend = () => (!!draft().trim() || pasted().length > 0 || files().length > 0) && !quoteLoading();
  const quoteLoading = () => { const d = replyTo(); return isLocal(d) && !!d.raw && !d.error; };
  // A send to the CLI's own input awaits it before the draft is cleared: a second press meanwhile is dropped.
  let typing = false;
  const send = async () => {
    const text = draft().trim();
    if (!canSend() || typing || replySending()) return;
    if (headless()) {
      const list = files();
      if (list.some((a) => a.error)) { setError(wording.comms.uploadFailed); return; }
      if (list.some((a) => !a.path)) { setError("the files are still uploading; send once they are ready"); return; }
      const pane = p.paneId;
      const to = replyTo();
      if (isLocal(to)) { if (!localReady(to)) return; }
      else if (to) { await sendReply(to, bodyOf({ text, images: pasted(), attached: list }), list); return; }
      const edit = editing(), session = p.sessionId;
      if (edit && edit.session !== session) { setBarNote("replyMoved"); return; }
      // Shown at once, dimmed; the input is free for the next message.
      const done = delivery.send({ pane, session }, { text, images: pasted(), attached: list, items: chat().items,
        ...(edit ? { edit: { key: edit.key, at: edit.at, reply: edit.reply } } : to ? { reply: { ...to, error: undefined } } : {}) });
      lastSent = text;
      setAttachments((m) => ({ ...m, [pane]: (m[pane] ?? []).filter((a) => !list.includes(a)) }));
      setDraft(""); setPasted([]); setError(null); histAt = -1; histDraft = "";
      input.style.height = "";
      followEnd();
      if (edit) leaveEdit(edit); else if (to) setReplies((all) => withReply(all, pane, null));
      await done;
      return;
    }
    typing = true;
    const pane = p.paneId;
    try {
      if (text) await api.sendText(pane, text);
      await api.sendKeys(pane, ["enter"]);
      if (!onScreen(pane)) { drafts.delete(pane); return; }
      lastSent = text;
      setHint((h) => ({ ...h, suggestion: "" }));
      setDraft(""); setPasted([]); histAt = -1; histDraft = "";
      setTimeout(readHint, 600); setTimeout(readHint, 2000);
      input.style.height = "";
    } catch (e) { failIn(pane, String(e)); }
    finally { typing = false; }
  };
  // The agent's input holds the images as `[Image #N]` placeholders; one
  // backspace there removes the last one (the CLI's cursor sits at its end),
  // so only the last pasted image can be dropped — like in the terminal.
  const dropLastImage = () => {
    if (!pasted().length) return;
    if (headless()) { setPasted((l) => l.slice(0, -1)); return; }
    const pane = p.paneId;
    api.sendKeys(pane, ["backspace"]).then(() => changePasted(pane, (l) => l.slice(0, -1)), (err) => failIn(pane, String(err)));
  };
  // ↑/↓ walk the session's own prompts (newest first) when the caret is on the
  // first/last line of the draft, like the CLI's history; the unsent draft is
  // kept at position -1 and comes back on the way down.
  const history = createMemo(() => {
    const out: string[] = [];
    for (const it of chat().items) if (it.kind === "user" && it.text && !hasMarks(it.text) && out[out.length - 1] !== it.text) out.push(it.text);
    return out.reverse();
  });
  let histAt = -1;
  let histDraft = "";
  createEffect(on(() => p.sessionId, () => { histAt = -1; histDraft = ""; }, { defer: true }));
  const onFirstLine = () => !input.value.slice(0, input.selectionStart).includes("\n");
  const onLastLine = () => !input.value.slice(input.selectionEnd).includes("\n");
  const browse = (dir: 1 | -1): boolean => {
    const h = history();
    const next = histAt + dir;
    if (next < -1 || next >= h.length) return false;
    if (histAt === -1) histDraft = draft();
    histAt = next;
    setDraft(next === -1 ? histDraft : h[next]);
    queueMicrotask(() => { grow(); input.setSelectionRange(input.value.length, input.value.length); });
    return true;
  };
  // `/…` at the start of the draft: a popup over the harness (skills and
  // commands of this pane's repository and the personal ones) and the CLI's
  // built-ins; ↑/↓ pick, Tab/Enter complete to `/name `, Esc closes.
  const slashAll = createMemo(() => {
    const own = live()?.commands ?? [];
    if (!headless() || !own.length) return slashItems(p.harness ?? [], pane()?.cwd);
    // Headless: the session lists what it takes (its skills, commands and the built-ins that work without a terminal).
    const known = new Map(slashItems(p.harness ?? [], pane()?.cwd).filter((x) => x.kind !== "builtin").map((x) => [x.name, x]));
    return own.map((c) => known.get(c.name) ?? { name: c.name, kind: "builtin" as const, description: c.description, source: "claude code", args: c.argumentHint || undefined });
  });
  /** (In an answer a command is only words: it stands behind the quote.) */
  const slashQ = () => (replyTo() || editing()?.reply ? null : slashQuery(draft()));
  const slash = createMemo(() => { const q = slashQ(); return q === null ? [] : slashMatches(slashAll(), q); });
  const [slashAt, setSlashAt] = createSignal(0);
  const [slashOff, setSlashOff] = createSignal(false); // Esc hides the popup for the current word
  createEffect(on(slashQ, () => { setSlashAt(0); setSlashOff(false); }));
  const slashOpen = () => slash().length > 0 && !slashOff();
  // The command already typed: its argument hint and description stay visible above the input while arguments are written.
  const typed = createMemo(() => (replyTo() || editing()?.reply ? null : slashCurrent(slashAll(), draft())));
  const complete = (name: string) => { setDraft(`/${name} `); queueMicrotask(() => { grow(); input.setSelectionRange(input.value.length, input.value.length); input.focus(); }); };

  const onKey = (e: KeyboardEvent) => {
    if (slashOpen()) {
      const to = cursorAfter(e.key, slashAt(), slash().length, "wrap");
      if (to !== null) { e.preventDefault(); setSlashAt(to); return; }
      if (e.key === "Tab" || (e.key === "Enter" && !e.shiftKey)) { e.preventDefault(); complete(slash()[slashAt()].name); return; }
      if (e.key === "Escape") { e.preventDefault(); setSlashOff(true); return; }
    }
    if (e.key === "ArrowUp" && !e.shiftKey && !e.ctrlKey && !e.altKey && onFirstLine() && browse(1)) { e.preventDefault(); return; }
    if (e.key === "ArrowDown" && !e.shiftKey && !e.ctrlKey && !e.altKey && onLastLine() && histAt >= 0 && browse(-1)) { e.preventDefault(); return; }
    if (e.key === "Tab" && !e.shiftKey && takeGhost()) { e.preventDefault(); return; }
    if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); void send(); }
    else if (e.key === "Backspace" && !draft() && pasted().length) { e.preventDefault(); dropLastImage(); }
    else if (e.key === "Escape") {
      if (editing()) { e.preventDefault(); cancelEdit(); return; }
      if (replyTo()) { e.preventDefault(); dropReply(); return; }
      if (headless()) void interrupt(); else void api.sendKeys(p.paneId, ["escape"]).catch(() => {});
    }
  };
  // An image on the clipboard cannot travel as text: forward the CLI's own
  // image-paste key (Alt+V on Windows, Ctrl+V elsewhere) to the pane and
  // Claude Code reads the clipboard itself (shows `[Image #N]`).
  // Thumbnails of the images pasted for the next message (the agent holds the bytes).
  const [pasted, setPasted] = createSignal<string[]>(drafts.get(p.paneId)?.pasted ?? []);
  // The pane this draft belongs to: props may already name the next pane by the time cleanup runs.
  let draftPane = p.paneId;
  const keep = (id: string) => {
    const text = draft(), imgs = pasted();
    if (text || imgs.length) drafts.set(id, { text, pasted: imgs }); else drafts.delete(id);
  };
  createEffect(on(() => p.paneId, (id, prev) => {
    if (prev === undefined || prev === id) return;
    keep(prev); draftPane = id;
    const d = drafts.get(id);
    setDraft(d?.text ?? ""); setPasted(d?.pasted ?? []); histAt = -1; histDraft = "";
    queueMicrotask(grow);
  }));
  onCleanup(() => keep(draftPane));
  /** The images of `pane`'s next message; when another chat came on screen meanwhile, those its draft keeps. */
  const changePasted = (pane: string, f: (l: string[]) => string[]) => {
    if (onScreen(pane)) { setPasted(f); return; }
    const d = drafts.get(pane) ?? { text: "", pasted: [] };
    drafts.set(pane, { ...d, pasted: f(d.pasted) });
  };
  const addImage = (pane: string, file: File) => {
    const reader = new FileReader();
    reader.onload = () => changePasted(pane, (l) => l.concat(String(reader.result)));
    reader.readAsDataURL(file);
  };
  // Any file (attach button, drop, or a file copied in Explorer and pasted)
  // goes up to the pane's server at once; the message names where it was saved.
  const files = createMemo(() => (attachments()[p.paneId] ?? []).filter((a) => !a.held));
  const addFiles = (list: File[]) => {
    if (!list.length) return;
    if (!headless()) { setError(wording.comms.deckOnly); return; }
    const pane = p.paneId;
    for (const file of list) {
      const id = newUploadId();
      setAttachments((m) => ({ ...m, [pane]: [...(m[pane] ?? []), { id, name: file.name, size: file.size, sent: 0 }] }));
      const alive = () => (attachments()[pane] ?? []).some((a) => a.id === id);
      uploadFile(file, (params) => api.agentCall(pane, "attach", params), (sent) => patchAttachment(pane, id, { sent }), () => !alive())
        .then((path) => patchAttachment(pane, id, { path }), (err) => {
          if (!alive()) return;
          const why = /unknown (agent )?method/i.test(String(err)) ? wording.comms.tooOld : String(err);
          patchAttachment(pane, id, { error: why });
          if (p.paneId === pane) setError(`${file.name}: ${why}`);
        });
    }
  };
  // Images become pasted images (sent inline, as before); everything else is attached as a file.
  const takeFiles = (list: File[]) => {
    const images = headless() ? list.filter((f) => IMAGE_TYPES.includes(f.type)) : [];
    for (const f of images) addImage(p.paneId, f);
    addFiles(list.filter((f) => !images.includes(f)));
  };
  let picker!: HTMLInputElement;
  const [dropping, setDropping] = createSignal(false);
  const hasFiles = (e: DragEvent) => !!e.dataTransfer?.types.includes("Files");
  const onDragOver = (e: DragEvent) => { if (!hasFiles(e) || !headless()) return; e.preventDefault(); e.dataTransfer!.dropEffect = "copy"; setDropping(true); };
  const onDragLeave = (e: DragEvent) => { if (!(e.currentTarget as Node).contains(e.relatedTarget as Node | null)) setDropping(false); };
  const onDrop = (e: DragEvent) => { if (!hasFiles(e)) return; e.preventDefault(); setDropping(false); takeFiles([...(e.dataTransfer?.files ?? [])]); input.focus(); };
  const onPaste = (e: ClipboardEvent) => {
    const all = [...(e.clipboardData?.items ?? [])].filter((i) => i.kind === "file").map((i) => i.getAsFile()).filter((f): f is File => !!f);
    if (all.some((f) => !f.type.startsWith("image/")) && headless()) { e.preventDefault(); takeFiles(all); return; }
    const files = all.filter((f) => f.type.startsWith("image/"));
    if (!files.length) return;
    if (e.clipboardData?.getData("text/plain")) return; // text wins; the image is a preview of it
    e.preventDefault();
    const file = files[0], pane = p.paneId;
    const keep = (): Promise<unknown> => (headless() ? Promise.resolve() : api.sendKeys(pane, [IMAGE_PASTE_KEY]));
    keep().then(() => addImage(pane, file), (err) => failIn(pane, String(err)));
  };
  // A new session in the same terminal starts with an empty agent input; a tab switch keeps the pane's own (see `keep`).
  // Props re-notify on every tree refresh with the same values, so compare: only a real session change clears.
  createEffect(on(() => [p.paneId, p.sessionId] as const, ([pane, sid], prev) => { if (!headless() && prev?.[0] === pane && prev[1] !== sid) setPasted([]); }, { defer: true }));
  const grow = () => { input.style.height = ""; input.style.height = `${Math.min(input.scrollHeight, 180)}px`; syncHl(); };
  // Code spans in the draft get a chip painted behind the textarea's own text
  // (a textarea cannot style parts of its text); the layer scrolls with it.
  let hl!: HTMLDivElement;
  const syncHl = () => { if (hl && input) hl.scrollTop = input.scrollTop; };

  // Activity line under the log while the agent works (Herdr's status, the
  // same signal the sidebar uses): a pulsing marker, a verb and the elapsed
  // time since the status went to working — what the CLI shows as `· Ripping…`.
  const [since, setSince] = createSignal<number | null>(null);
  const [now, setNow] = createSignal(Date.now());
  createEffect(on(status, (st) => setSince(st === "working" ? (since() ?? Date.now()) : null)));
  onMount(() => { const t = setInterval(() => setNow(Date.now()), 1000); onCleanup(() => clearInterval(t)); });
  const elapsed = () => { const s = since(); if (s === null) return ""; const d = Math.max(0, Math.round((now() - s) / 1000)); return d >= 60 ? `${Math.floor(d / 60)}m ${d % 60}s` : `${d}s`; };

  // The CLI's own input box, read from the pane after output settles: its
  // ghost suggestion is shown in Deck's input (Tab takes it, as in the CLI)
  // and its status line ("bypass permissions on …") under the input.
  const [hint, setHint] = createSignal<InputHint>({ suggestion: "", status: "", below: [], activity: "" });
  // A numbered menu the CLI is showing (permission prompt, AskUserQuestion…),
  // drawn as a card; a click moves the CLI's cursor with arrow keys and Enter.
  const [menu, setMenu] = createSignal<CliMenu | null>(null);
  /** The chats a choice is on its way in. */
  const [choices, setChoices] = createSignal<ReadonlySet<string>>(new Set());
  const choosing = () => choices().has(p.paneId);
  const readHint = debounceTrailing(() => {
    if (headless()) return; // no terminal to read
    const id = p.paneId;
    api.paneRead(id, 40).then(({ read }) => {
      if (disposed || id !== p.paneId) return;
      setHint(inputHint(read.text));
      // a menu is only a menu while the agent waits for an answer
      if (!choosing()) setMenu(status() === "blocked" ? menuOf(read.text) : null);
    }, () => {});
  }, 300);
  const choose = async (index: number) => {
    const m = menu();
    if (!m || choosing()) return;
    const pane = p.paneId;
    setChoices((s) => new Set(s).add(pane));
    try {
      const d = index - m.current;
      const keys = Array.from({ length: Math.abs(d) }, () => (d > 0 ? "down" : "up"));
      if (keys.length) await api.sendKeys(pane, keys);
      await api.sendKeys(pane, ["enter"]);
      if (onScreen(pane)) setMenu(null);
    } catch (e) { failIn(pane, String(e)); } finally { setChoices((s) => { const n = new Set(s); n.delete(pane); return n; }); readHint(); }
  };
  // (Its options would go to the chat shown now.)
  createEffect(on(cameTo, () => setMenu(null), { defer: true }));
  createEffect(on(() => [p.outputTick, p.paneId, status()], () => { if (status() !== "blocked") setMenu(null); readHint(); }));
  onCleanup(() => readHint.cancel());
  // What was just sent must not come back as a "suggestion" from a stale screen read.
  let lastSent = "";
  const ghost = () => { const g = (!draft() && hint().suggestion) || ""; return g && g !== lastSent ? g : ""; };
  // Permission mode from the CLI's status line; the chip in the header cycles it (Shift+Tab in the CLI).
  const mode = createMemo(() => cliMode(hint().status));
  const cycleMode = () => { const pane = p.paneId; return api.sendKeys(pane, ["shift+tab"]).then(() => setTimeout(readHint, 400), (e) => failIn(pane, String(e))); };
  // Headless: the session's own mode and model, changed through `deck.agent.set`.
  const why = (e: unknown) => (e instanceof NotConfirmed ? wording.comms.unsure : reasonOf(e));
  const setAgent = (params: Record<string, unknown>) => { const pane = p.paneId; return api.command(pane, "set", params).catch((e) => failIn(pane, why(e))); };
  const agentMode = () => live()?.permissionMode ?? "default";
  const [modelMenu, setModelMenu] = createSignal(false);
  const [modeMenu, setModeMenu] = createSignal(false);
  /** Its maker's name is the first to go where the line is narrow. */
  const modelName = () => { const [, maker, name] = /^(CLAUDE-)?(.*)$/.exec((live()?.model ?? "MODEL").toUpperCase())!; return <><Show when={maker}><span class="ch-word">{maker}</span></Show>{name}</>; };
  /** Closes the head's open list. The keyboard goes back to the button that opened it, unless it is somewhere else already. */
  const closePop = (esc = false) => {
    const held = document.activeElement, back = head.querySelector<HTMLElement>("[aria-haspopup][aria-expanded=true]");
    const inside = esc || !held || held === document.body || !!held.closest(".model-pop");
    setModeMenu(false); setModelMenu(false);
    if (inside) back?.focus({ preventScroll: true });
  };
  const onPopKey = (e: KeyboardEvent) => { if (e.key === "Escape" && headless() && (modeMenu() || modelMenu())) { e.preventDefault(); e.stopPropagation(); closePop(true); } };
  onMount(() => onCleanup(listenWindowKeys(window, onPopKey)));
  const interrupt = async () => {
    const wasWorking = status() !== "idle", pane = p.paneId;
    try { await api.command(pane, "interrupt"); } catch (e) { failIn(pane, why(e)); return; }
    // Like Claude Code: the message the stopped turn answered goes back to
    // the input, to be added to and sent again in its place.
    if (pane !== p.paneId || !wasWorking || editing() || replyTo() || draft().trim()) return;
    const last = [...chat().items].reverse().find((it) => it.kind === "user");
    if (last && last.kind === "user" && last.at !== undefined) await startEdit(last);
  };
  /** The answer to a question of this session, or of one of its workers; true: it has one, given here or elsewhere. */
  const answer = async (paneId: string, requestId: string, response: Record<string, unknown>, then?: "acceptEdits"): Promise<boolean> => {
    const shownIn = p.paneId;
    // The card goes with its focused button: the keyboard goes on in the next question, else in the composer.
    const from = document.activeElement as HTMLElement | null, card = from?.closest(".chat-menu");
    const goOn = (to: () => HTMLElement | null | undefined) => focusSoon(() => (card && p.paneId === shownIn && [document.body, from].includes(document.activeElement as HTMLElement) ? to() : null));
    const next = () => [...scroller.querySelectorAll(".chat-menu")].filter((c) => c !== card && !c.closest("[inert]")).map((c) => c.querySelector<HTMLElement>(":is(button,input):not(:disabled)")).find(Boolean) ?? input;
    try {
      await api.command(paneId, "respond", { request_id: requestId, response });
    } catch (e) {
      if (/already_answered|is not open/.test(String(e))) { goOn(next); return true; }
      failIn(shownIn, why(e));
      goOn(() => from);
      return false;
    }
    goOn(next);
    if (then) await api.command(paneId, "set", { permission_mode: then }).catch((e) => failIn(shownIn, why(e)));
    return true;
  };
  /** Why the questions of a chat cannot be answered now. */
  const held = (away: boolean) => { const h = heldBy(p.node?.(), away); return h && wording.comms.askHeld[h]; };
  /** Every question to answer here: this session's, then its workers' (answered here, sent to the worker). By name, so that a card stays while its record changes. */
  type Question = { paneId: string; name: string | null; ask: Ask; away: boolean };
  const questions = createMemo(() => {
    const out = new Map<string, Question>();
    const a = live();
    for (const ask of a?.asks ?? []) out.set(`${p.paneId} ${ask.requestId}`, { paneId: p.paneId, name: null, ask, away: a?.connected === false });
    for (const w of p.crewAsks?.() ?? []) for (const ask of w.asks) out.set(`${w.paneId} ${ask.requestId}`, { paneId: w.paneId, name: w.name, ask, away: w.away });
    return out;
  });
  const questionKeys = createMemo(() => [...questions().keys()], [], { equals: (a, b) => a.length === b.length && a.every((x, i) => x === b[i]) });
  // What the agent says until the transcript has it: its finished messages, and the one being written.
  const writing = createMemo((): string[] => {
    const a = live(), { items, after, about, handed: gave } = chat();
    if (!a || !loaded()) return [];
    const plain = (text: string) => told(spoken(text).trim()).text;
    const fresh = unread(a.said, (s) => cur.builder.has(s.uuid) || written(items, plain(s.text))).map((s) => s.text);
    if (a.streaming && !written(items, plain(a.streaming))) fresh.push(a.streaming);
    return fresh.flatMap((text) => {
      const raw = spoken(text).trim();
      const { text: words, brief, note } = told(raw);
      if (!words || maybeSilent(raw)) return [];
      if (!isMain()) return [words];
      // As it will stand once it is written (src/brief.ts).
      if (after && !standsAlone(note, about)) return [];
      return [shortOf({ text: words, brief }, gave).text];
    });
  });
  const streaming = createMemo(() => writing().filter(Boolean).join("\n\n"));
  createEffect(() => { const all = writing(); if (all.length) streamedHeads = all.map((t) => t.slice(0, 200)); });
  const notes = createMemo(() => (live()?.notes ?? []).slice(-3));
  /** Of a chat without messages: whether it has none, or they are not here. */
  const blank = () => blankOf({ session: p.sessionId, read: wasRead(), known: !headless() || !!live(), held: heldBy(p.node?.(), false) });
  const blankText = () => {
    switch (blank()) {
      case "offline": return `· ${lexicon.linkStates.lost} · ${lexicon.empty.data} ·`;
      case "linking": return wording.comms.connecting;
      case "loading": return `· ${wording.comms.leftOut.loading} ·`;
      default: return wording.comms.none;
    }
  };
  const takeGhost = () => { const g = ghost(); if (!g) return false; setDraft(g); queueMicrotask(grow); return true; };

  // Sub-agents (and background shells) of the session, for the AGENTS panel.
  // (The tasks apart: the record is another one at every piece of an answer.)
  const tasks = createMemo(() => live()?.tasks);
  const agents = createMemo(() => subAgents(chat().items, chat().taskNotes, tasks()));
  // DAEMONS on the chat's right: shown or hidden per run (dock.ts); the window's right side asks how much room it takes.
  const agentsOpen = () => daemonsOpen(p.paneId);
  createEffect(() => setDaemonsWidth(agentsOpen() && agents().length ? Math.min(340, window.innerWidth * 0.38) : 0));
  onCleanup(() => setDaemonsWidth(0));
  const agentsRunning = createMemo(() => agents().filter((a) => a.state === "running").length);

  // Full-size view of a thumbnail; click or Esc closes.
  const onZoomKey = (e: KeyboardEvent) => { if (e.key === "Escape" && zoom()) { e.stopPropagation(); setZoom(null); } };
  onMount(() => { window.addEventListener("keydown", onZoomKey, true); onCleanup(() => window.removeEventListener("keydown", onZoomKey, true)); });

  return (
    <PartsProvider value={parts}>
    <div class={`term chat${dropping() ? " dropping" : ""}`} onContextMenu={(e) => e.preventDefault()} onDragOver={onDragOver} onDragLeave={onDragLeave} onDrop={onDrop}>
      <Reveal as="veil" when={dropping()}><div class="chat-drop">DROP TO ATTACH</div></Reveal>
      <Reveal as="veil" when={zoom()}>{(src) => <div class="veil zoom" onClick={() => setZoom(null)}><img src={src()} /></div>}</Reveal>
      <div class="th" ref={head}>
        <span class="ch-t" title={header().title}><span class="ch-s" title={runState(status())}><RunMark state={RUN_STATE[stateOf(status(), false)]} /></span><span class="ch-n">{header().title}</span></span>
        <span class="micro ch-w" title={header().where}>{header().where}</span>
        <BackToMain tree={p.tree} paneId={p.paneId} onOpen={p.onOpenRun} />
        <Show when={!headless() && hint().status}><Button variant={MODE_VARIANT[mode().mode]} icon={<Icon name="action.mode" />} onClick={cycleMode} title="Claude Code permission mode · click = Shift+Tab (cycle)">{MODE_LABEL[mode().mode]}</Button></Show>
        <Show when={headless()}>
          <Button class="ch-mode" variant={MODE_VARIANT[agentMode()] ?? "quiet"} icon={<Icon name="action.mode" />} aria-haspopup="menu" aria-expanded={modeMenu()}
            onClick={() => { setModelMenu(false); setModeMenu(!modeMenu()); }} title={wording.comms.modeHint}>{MODE_TITLE[agentMode()] ?? agentMode().toUpperCase()} <FoldIcon open /></Button>
          <Button aria-haspopup="menu" aria-expanded={modelMenu()} onClick={() => { setModeMenu(false); setModelMenu(!modelMenu()); }} title={`${wording.comms.modelHint}: ${live()?.model ?? "—"}`}>{modelName()} <FoldIcon open /></Button>
          <Show when={status() !== "idle"}><Button icon={<Icon name="state.stopped" />} onClick={interrupt} aria-label={wording.comms.abort} title={wording.comms.abortHint}><span class="ch-word">{wording.comms.abort}</span></Button></Show>
        </Show>
        <Button variant={agentsRunning() ? "secondary" : "quiet"} aria-pressed={agentsOpen()} onClick={() => showDaemons(p.paneId, !agentsOpen())}
          aria-label={wording.comms.daemons(agentsRunning(), agents().length)} title={wording.comms.daemonsHint} icon={<Icon name="nav.daemons" />}><span class="ch-word">{lexicon.sections.daemons} </span>{agentsRunning() ? `${agentsRunning()}/` : ""}{agents().length}</Button>
        <Show when={p.onTerminal}>{(t) => <Button title="raw terminal (prompts, menus, the CLI itself)" onClick={t()}>TERM</Button>}</Show>
      </div>
      <Reveal as="menu" when={headless() && modeMenu()}>
        <div class="model-pop mode-pop ui-pop is-scroll" onMouseLeave={() => closePop()}>
          <For each={PERMISSION_MODES}>{(m) => (
            <button class={`slash-it ui-row ${m === agentMode() ? "cur" : ""}`} onClick={() => { closePop(); void setAgent({ permission_mode: m }); }}>
              <span class="sn">{MODE_TITLE[m]}</span><span class="sd">{MODE_HINT[m]}</span>
            </button>
          )}</For>
        </div>
      </Reveal>
      <Reveal as="menu" when={headless() && modelMenu()}>
        <div class="model-pop ui-pop is-scroll" onMouseLeave={() => closePop()}>
          <For each={live()?.models ?? []} fallback={<div class="micro">{wording.comms.noModels}</div>}>{(m) => (
            <button class="slash-it ui-row" onClick={() => { closePop(); void setAgent({ model: m.value === "default" ? null : m.value }); }}>
              <span class="sn">{m.displayName}</span><span class="sd">{m.description}</span>
            </button>
          )}</For>
        </div>
      </Reveal>
      <div class="chat-row">
      <div class="pane-body">
        <div class={`chat-log${feed() ? " feed" : ""}`} style={signs()} ref={(el) => { scroller = el; el.addEventListener("load", followEnd, true); }} onScroll={onScroll}>
          <Show when={truncated()}><div class="chat-note chat-older">
            <Show when={!older()} fallback={<span>· loading {older() === "all" ? "the whole history" : "earlier messages"}… ·</span>}>
              <button class="lnk" title="load the messages above (scrolling up does it too)" onClick={() => void loadOlder()}><Icon name="action.up" /> earlier messages</button>
              <span> · </span>
              <button class="lnk" title="load the whole conversation, from its first message" onClick={() => void loadOlder(true)}>from the start</button>
            </Show>
          </div></Show>
          <Show when={blank() && !shown().length && !pend().length && !error() && !readError() && !streaming() && !questionKeys().length}><div class="chat-note chat-start">
            <div>{blankText()}</div>
            <Show when={headless() && blank() === "new"}><div class="micro">Claude works on <b>{p.machine || wording.common.thisNode}</b> in <b>{pane()?.cwd || "its home folder"}</b>{wording.comms.noneHint}</div></Show>
          </div></Show>
          <For each={shown()}>{(it, i) => (
            <>
              <Show when={it.kind === "report" ? it : null} keyed fallback={<Show when={!hidden().has(it.key)}><Item it={it} brief={isMain()} enter={enters(it)} feed={feed()} tip={titleTip}
                title={it.kind === "assistant" ? report(handedBy(it.key).length === 1 ? handedBy(it.key)[0] : it.about)?.title : undefined}
                acts={it.kind === "assistant" && !it.summary ? <Show when={handedBy(it.key).length} fallback={it.about ? acts(it.about, it.text) : undefined}>
                  <For each={handedBy(it.key)}>{(event) => acts(event, it.text, () => handedBy(it.key).length > 1)}</For>
                </Show> : undefined}
                answering={isLocal(replyTo()) && (replyTo() as LocalReply).message === messageId(it)}
                reply={headless() && quotable(it) ? { label: replyLabel(), to: here(), on: () => startLocal(it) } : undefined}
                editing={editing()?.key === it.key} onEdit={headless() && it.kind === "user" && it.at !== undefined ? () => void startEdit(it) : undefined} /></Show>}>{(rep) => (
                <Show when={!hidden().has(rep.key)}><ReportCard note={rep.note} report={report(rep.note.event)} when={clock(rep.ts)} md={md} tip={titleTip} enter={enters(rep)} aside={said().get(rep.key)} acts={acts(rep.note.event)} /></Show>
              )}</Show>
              <Show when={footers().get(i())}>{(f) => (
                <Show when={!f().open || status() !== "working"}>
                  <div class="turn-foot">{fmtDuration(f().ms)} · {wording.comms.turnComplete} <span class="when">{clock(f().end)}</span><Show when={meterOf(f().ctx, i())}>{(m) => <span class="turn-meter"> · {m()}</span>}</Show></div>
                </Show>
              )}</Show>
              <For each={given().get(it.key) ?? []}>{(r) => <GivenReplyCard reply={r} title={report(r.event)?.title} when={clock(r.at)} words={(text) => <UserText text={text} />} />}</For>
            </>
          )}</For>
          <Show when={streaming()}>{(text) => (
            <div class={`msg agent live${calm ? "" : " msg-enter"}`}><div class="bub">
              <Show when={feed()} fallback={<div class="who">CLAUDE <span class="when">{status() === "idle" ? "" : "writing…"}</span></div>}>
                <Who title={report(chat().about)?.title} when={status() === "idle" ? "" : "writing…"} tip={titleTip} />
              </Show>
              <div class="mdtext" innerHTML={md(text())} />
            </div></div>
          )}</Show>
          <For each={onTheWay()}>{(m) => (
            <div class={`msg user pending ${m.state}`}><div class="bub">
              <div class="who">YOU <span class="when">{clock(m.at)} · {wording.comms.pending[m.state === "queued" && status() === "idle" ? "sending" : m.state]}</span></div>
              <Show when={quoteIn(m)}>{(q) => <Quote of={q()} when={clock} />}</Show>
              <Show when={m.text}><div class="utext"><UserText text={m.text} /></div></Show>
              <Show when={m.images.length}><div class="chat-thumbs"><For each={m.images}>{(src) => <img class="thumb" src={src} />}</For></div></Show>
              <Show when={m.files.length}><div class="chat-files sent"><For each={m.files}>{(name) => <div class="fchip ok"><Icon name="nav.file" /><span class="fn">{name}</span></div>}</For></div></Show>
              <Show when={m.state === "failed"}>
                <div class="pend-fail">{m.error}</div>
                <CardActions align="end"><Button disabled={inputTaken(m)} title={inputTaken(m) ? wording.comms.replyHeld : undefined} onClick={() => unsend(m)}>{wording.comms.pendingEdit}</Button><Button variant="secondary" onClick={() => retry(m)}>{wording.comms.pendingRetry}</Button></CardActions>
              </Show>
            </div></div>
          )}</For>
          <Show when={headless()}>
            {p.signIn?.()}
            <For each={questionKeys()}>{(key) => {
              const q = createMemo<Question>((was) => questions().get(key) ?? was!);
              const card = () => <AskCard ask={q().ask} md={md} held={held(q().away)} answer={(r, then) => answer(q().paneId, q().ask.requestId, r, then)} />;
              return q().name === null ? card() : (
                <div class="ask-from">
                  <div class="chat-note" title={wording.comms.askFromHint}>{wording.comms.askFrom(q().name ?? "")}</div>
                  {card()}
                </div>
              );
            }}</For>
            <Show when={live()?.host.state === "exited"}>
              <Fault>{wording.comms.exited(live()?.host.detail ?? "no detail")}</Fault>
            </Show>
            <For each={notes()}>{(n) => <Show when={n.kind === "error"} fallback={<div class="chat-note">{n.text}</div>}><Fault>{n.text}</Fault></Show>}</For>
            <Show when={live()?.linkError}>{(e) => <Fault>{wording.comms.linkLost(e())}</Fault>}</Show>
            <Show when={!live()}><div class="chat-note">{wording.comms.connecting}</div></Show>
            <Show when={["old", "syncing"].includes(p.mark?.()?.kind ?? "") && p.mark?.()}>{(m) => <div class="chat-note">· {m().title} ·</div>}</Show>
          </Show>
          <Show when={!headless() && menu()} fallback={
            <Show when={!headless() && status() === "blocked"}>
              <div class="chat-blocked" onClick={() => p.onTerminal?.()}><StateIcon state="input" /> {wording.comms.terminalInput}</div>
            </Show>
          }>
            {(m) => (
              <ActionCard kind="menu" heading={<>{m().title || wording.comms.asks}</>}>
                <For each={m().options}>{(o, i) => (
                  <Option mark={o.n} label={o.label} state={i() === m().current ? "selected" : undefined} disabled={choosing()} onPick={() => choose(i())} />
                )}</For>
                <CardActions align="end" note={<span>click an option · it is chosen in the CLI</span>}><Button onClick={() => p.onTerminal?.()}>TERM</Button></CardActions>
              </ActionCard>
            )}
          </Show>
          <Show when={readError()}>{(e) => <Fault>{e()}</Fault>}</Show>
          <Show when={error()}>{(e) => <Fault>{e()}</Fault>}</Show>
        </div>
        <Show when={!atBottom()}><button class="chat-down" title={wording.nav.latestHint} onClick={toEnd}><Icon name="action.down" /> {wording.nav.latest}</button></Show>
        <div class={`chat-state is-${status()}`}>
          <span class="cs-st"><Show when={since() !== null} fallback={<><RunMark state={RUN_STATE[stateOf(status(), false)]} /><b>{runState(status())}</b></>}>
            <Think size={18} /><b>{hint().activity || wording.comms.executing}</b><span class="cs-n">{elapsed()}{chat().pendingTools ? ` · ${wording.comms.toolsMicro(chat().pendingTools)}` : ""}</span>
          </Show></span>
          <Show when={!replyTo()}><span class="cs-to" title={here()}><Icon name="action.right" /><span>{here()}</span></span></Show>
          <span class="cs-keys"><b>Shift+Enter</b> newline · <b>↑↓</b> history · <Show when={!headless()}><b>Tab</b> take suggestion · </Show><b>Esc</b> {wording.comms.abortKey} · <b>Ctrl+V</b> image<Show when={headless()}> · <b>+</b> or drop · files</Show></span>
          <Show when={mode().rest}>{(st) => <span class="cli-status" title="the CLI's status line">{st()}</span>}</Show>
        </div>
        <Reveal when={pasted().length}>
          <div class="chat-pending">
            <For each={pasted()}>{(src, i) => (
              <div class="pend">
                <img class="thumb" src={src} onClick={() => setZoom(src)} title="click to view" />
                <Show when={i() === pasted().length - 1}><button class="x" title="remove (Backspace)" onClick={dropLastImage}><Icon name="action.close" /></button></Show>
              </div>
            )}</For>
          </div>
        </Reveal>
        <Reveal when={files().length}>
          <div class="chat-files">
            <For each={files()}>{(a) => (
              <div class={`fchip${a.error ? " err" : a.path ? " ok" : ""}`} title={a.error ?? a.path ?? "uploading…"}>
                <span class="fn">{a.name}</span>
                <span class="fs">{a.error ? wording.comms.failed : a.path ? sizeLabel(a.size) : `${a.size ? Math.floor((a.sent / a.size) * 100) : 0}%`}</span>
                <button class="x" title="remove" onClick={() => dropAttachment(p.paneId, a.id)}><Icon name="action.close" /></button>
              </div>
            )}</For>
          </div>
        </Reveal>
        <For each={doubtful()}>{(m) => (
          <Notice tone="warning">
            <div class="unsure"><b>{wording.comms.pending.unsure}</b> <span class="micro">{clock(m.at)}</span> {m.text || m.files.join(", ") || wording.comms.images(m.images.length)}<Show when={quoteIn(m)}>{(q) => <div class="micro"><Icon name="action.reply" /> {quoteLine(q().quote)}</div>}</Show></div>
            <CardActions align="end" note={m.silent && !m.hint ? undefined : <span class="micro">{wording.comms.unsureHint}</span>}>
              <Button onClick={() => drop(m)}>{wording.comms.pendingDrop}</Button><Button disabled={inputTaken(m)} title={inputTaken(m) ? wording.comms.replyHeld : undefined} onClick={() => unsend(m)}>{wording.comms.pendingEdit}</Button><Button variant="secondary" onClick={() => retry(m)}>{wording.comms.pendingRetry}</Button>
            </CardActions>
          </Notice>
        )}</For>
        <Show when={editing()}>{(e) => (
          <div class="chat-editing chat-edit" role="status"><span><Icon name="action.edit" /> {wording.comms.editing}</span><span class="sp" /><button class="lnk" onClick={cancelEdit}>{wording.comms.editCancel}</button>
            <Show when={e().reply}>{(r) => <div class="eq"><Icon name="action.reply" /> {quoteLine(r().quote)}</div>}</Show>
            <Show when={barNote()}>{(n) => <div class="re">{wording.comms[n() as "replyBusy" | "replyMoved"]}</div>}</Show>
          </div>
        )}</Show>
        <Show when={replyTo()}>{(d) => <ReplyBar draft={d()} report={report(eventOf(d()))} here={here()} when={clock} sending={replySending()} onDrop={dropReply} />}</Show>
        <div class="chat-input">
          <span class="chat-prompt"><Icon name="nav.fold" /></span>
          <Show when={headless()}>
            <button class="chat-attach" title={wording.comms.attach} onClick={() => picker.click()}><Icon name="action.add" /></button>
            <input ref={picker} type="file" multiple hidden onChange={(e) => { addFiles([...(e.currentTarget.files ?? [])]); e.currentTarget.value = ""; }} />
          </Show>
          <Show when={!headless() && pasted().length}><span class="chat-chip" title={headless() ? "sent with the message" : "in Claude's input; Enter sends"}>{pasted().map((_, i) => `[Image #${i + 1}]`).join(" ")}</span></Show>
          <div class="chat-field">
            <Reveal as="up" when={slashOpen()}>
              <div class="slash-pop ui-pop is-scroll">
                <For each={slash()}>{(it, i) => (
                  <div class={`slash-it ui-row ${i() === slashAt() ? "cur" : ""}`} onMouseDown={(e) => { e.preventDefault(); complete(it.name); }} onMouseMove={() => setSlashAt(i())}>
                    <span class="sn">/{it.name}<Show when={it.args}>{(a) => <i class="sa"> {a()}</i>}</Show></span>
                    <span class={`sk ${it.kind}`}>{it.kind === "builtin" ? "cli" : `${it.kind} · ${it.source}`}</span>
                    <span class="sd">{it.description}</span>
                  </div>
                )}</For>
              </div>
            </Reveal>
            <Show when={!slashOpen() && typed()}>{(t) => (
              <div class="slash-hint">
                <span class="sn">/{t().item.name}</span>
                <Show when={t().item.args}>{(a) => <span class={`sa ${t().args ? "" : "want"}`}>{a()}</span>}</Show>
                <span class={`sk ${t().item.kind}`}>{t().item.kind === "builtin" ? "cli" : `${t().item.kind} · ${t().item.source}`}</span>
                <span class="sd">{t().item.description}</span>
              </div>
            )}</Show>
            <Show when={ghost()}>{(g) => <div class="ghost">{g()} <kbd onClick={takeGhost} title="take the suggestion (or press Tab)">TAB</kbd></div>}</Show>
            <div class="chat-hl" ref={hl} aria-hidden="true"><For each={codeSpans(draft())}>{(s) => (s.kind === "text" ? s.text : <mark>{s.text}</mark>)}</For>{"\n"}</div>
            <textarea ref={input} rows={1} value={draft()} readOnly={replySending()} aria-describedby={replyTo() ? "chat-reply" : undefined} placeholder={ghost() ? "" : "message"}
              onInput={(e) => { setDraft(e.currentTarget.value); histAt = -1; grow(); }} onScroll={syncHl} onKeyDown={onKey} onPaste={onPaste} spellcheck={false} />
          </div>
          <KeyButton class="chat-send" keyName={wording.comms.sendKey} label={wording.comms.send} shortcut="Enter" disabled={!canSend() || replySending()}
            onClick={() => { void send(); input.focus(); }} />
        </div>
        <Show when={hint().below.length}>
          <div class="chat-panel" title="what the CLI shows below its input">
            <For each={hint().below}>{(l) => <div>{l}</div>}</For>
          </div>
        </Show>
      </div>
      <Reveal as="window" when={stopAsk()}>{(a) => {
        const { pane, event, title } = a();
        let keep: HTMLButtonElement | undefined;
        return (
          <Dialog tone="danger" onClose={() => setStopAsk(null)} label={wording.comms.stopTitle} title={wording.comms.stopTitle} initialFocus={() => keep}
            actions={<><Button ref={keep} keyName="Esc" onClick={() => setStopAsk(null)}>{lexicon.verbs.cancel}</Button>
              <Button variant="danger" onClick={() => { setStopAsk(null); void closeRun(pane, event, true); }}>{wording.comms.stopConfirm}</Button></>}>
            <div class="wiz-desc">{wording.comms.stopText(title)}</div>
          </Dialog>
        );
      }}</Reveal>
      {titleTip.view("top", (t) => t)}
      <Reveal as="side" still={() => calm} when={agentsOpen() && agents().length}><AgentsPanel agents={agents()} now={now()} pinned={daemons().pinned} onPin={pinDaemons} onClose={() => showDaemons(p.paneId, false)} /></Reveal>
      </div>
    </div>
    </PartsProvider>
  );
}

/** The user's own text: plain, except `inline code` and ```fenced``` blocks, shown like the agent's. */
const UserText = (p: { text: string }) => <Pieces text={p.text} draw={(t) => {
  // (Of a text that was left out the files stand in it, too.)
  const { text, files } = splitAttachments(t);
  return <><For each={withQuotes(text)}>{(x) => (typeof x === "string" ? <UserWords text={x} /> : <Quote of={x} when={clock} />)}</For><SentFiles paths={files} /></>;
}} />;
function UserWords(p: { text: string }) {
  // A block is its own line, so the newlines around it would only add blank lines.
  const spans = () => codeSpans(p.text).map((s, i, all) => (s.kind !== "text" ? s : {
    ...s, text: s.text.replace(all[i - 1]?.kind === "block" ? /^\n/ : /^(?!)/, "").replace(all[i + 1]?.kind === "block" ? /\n$/ : /$(?!)/, ""),
  }));
  return <For each={spans()}>{(s) => (s.kind === "text" ? s.text : s.kind === "code" ? <code>{codeBody(s)}</code> : <pre class="ublock"><code>{codeBody(s)}</code></pre>)}</For>;
}

/** ↩ in a message's header: answers it in its own chat. Its place is kept while it is not shown. */
interface ReplyAct { label: string; /** Whom it goes to. */ to: string; on: () => void }
const ReplyButton = (p: { it: ChatItem & { kind: "user" | "assistant" }; act?: ReplyAct; on?: boolean; /** Drawn in full; until then the button is its words and the sign's room. */ near: boolean }) => (
  <Show when={p.act}>{(a) => (
    <Button size="compact" variant="quiet" icon={p.near || p.on ? <Icon name="action.reply" /> : undefined} plain={!p.near && !p.on} class={p.near || p.on ? "msg-reply" : "msg-reply is-far"} data-message={messageId(p.it)} aria-pressed={!!p.on} aria-label={`${a().label}: ${authorOf(p.it.kind)}, ${clock(p.it.ts)}`} title={wording.comms.replyHint(a().to)} onClick={() => a().on()}>{a().label}</Button>
  )}</Show>
);

/** Without a pointer that hovers every action is in view at once (reports.css). */
const NO_HOVER = typeof matchMedia === "function" && matchMedia("(hover:none)").matches;
function Item(p: { it: ChatItem; enter?: boolean; editing?: boolean; onEdit?: () => void;
  reply?: ReplyAct; /** The input answers this message now. */ answering?: boolean;
  /** A MAIN's chat: a long message shows its short part. */
  brief?: boolean;
  /** An orchestrator's chat: each of Claude's messages names the task it is about, when it is about one. */
  feed?: boolean; title?: string; tip: TitleTip; acts?: JSX.Element }) {
  const it = p.it;
  // A message's own actions are drawn when the pointer or the keyboard first comes to it: a long chat has one row of them per message.
  const [near, setNear] = createSignal(NO_HOVER);
  const come = () => setNear(true);
  const pen = () => (near() ? [<Icon name="action.edit" />, " "] : null);
  switch (it.kind) {
    case "user":
      return (
        <div class={`msg user${p.editing ? " editing" : ""}${p.answering ? " answering" : ""}`} onPointerOver={come} onFocusIn={come}><div class="bub">
          <div class="who">YOU <span class="when">{clock(it.ts)}</span><Show when={p.onEdit}>{(f) => <span class={near() ? "msg-edit" : "msg-edit is-far"} title={wording.comms.editHint} onClick={f()}>{pen()}{wording.comms.pendingEdit}</span>}</Show><ReplyButton it={it} act={p.reply} on={p.answering} near={near()} /></div>
          <Show when={it.reply}>{(r) => <Quote of={r()} when={clock} />}</Show>
          <Show when={it.text}><div class="utext"><UserText text={it.text} /></div></Show>
          <Show when={it.images.length}><div class="chat-thumbs"><For each={it.images}>{(src) => (hasMarks(src) ? <SentPicture src={src} /> : src ? <img class="thumb" src={src} onClick={() => setZoom(src)} title="click to view" /> : <span class="thumb none">image</span>)}</For></div></Show>
          <SentFiles paths={it.files} />
        </div></div>
      );
    case "assistant":
      return (
        <div class={`msg agent${it.summary ? " summary" : ""}${p.enter ? " msg-enter" : ""}${p.answering ? " answering" : ""}`} onPointerOver={come} onFocusIn={come}><div class="bub">
          <Show when={p.feed} fallback={<div class="who">CLAUDE <span class="when">{clock(it.ts)}</span><Show when={it.summary}><span class="tag">· summary</span></Show><ReplyButton it={it} act={p.reply} on={p.answering} near={near()} /></div>}>
            <Who title={p.title} task={!!it.handed} when={clock(it.ts)} tip={p.tip}><Show when={it.summary}><span class="tag">· summary</span></Show><ReplyButton it={it} act={p.reply} on={p.answering} near={near()} /></Who>
          </Show>
          <Show when={p.brief && !it.summary} fallback={<MdText text={it.text} md={md} />}>
            <Brief short={shortOf(it, it.handed)} full={it.text} md={md} />
          </Show>
          {p.acts}
        </div></div>
      );
    case "compact":
      return <Compact text={it.text} ts={it.ts} />;
    case "report": return null; // drawn by ReportCard
    case "tools":
      return <ToolRun calls={it.calls} enter={p.enter} />;
    case "system":
      if (it.subtype === LEFT_OUT) return <div class="msg sys"><Pieces text={it.text} /></div>;
      return <div class="msg sys"><span class="who">{it.subtype.replace(/_/g, " ").toUpperCase()}</span> <Pieces text={it.text} /></div>;
  }
}

/** A picture the user sent that the page left out: `data:<type>;base64,` and its mark. */
function SentPicture(p: { src: string }) {
  const e = () => piecesOf(p.src).find((x): x is Elided => typeof x !== "string");
  return <Show when={e()} keyed>{(x) => <LatePicture e={x} type={/^data:([^;,]+)/.exec(p.src)?.[1]} onZoom={setZoom} />}</Show>;
}

/** What went wrong in this chat, in words. */
const Fault = (p: { children: JSX.Element }) => <div class="chat-note err chat-fault"><Notice tone="danger">{p.children}</Notice></div>;

/** Context compaction: the injected summary, folded to one line until clicked. */
function Compact(p: { text: string; ts: number }) {
  const [open, setOpen] = createSignal(false);
  return (
    <div class="msg tools">
      <button class="step ui-row" aria-expanded={open()} onClick={() => setOpen(!open())}>
        <Sign name="nav.file" /><b>{lexicon.flavor.memoryDefrag}</b>
        <span class="sum">context compacted · continuation summary loaded</span>
        <span class="when">{clock(p.ts)}</span><Sign name="nav.fold" class={open() ? "ui-fold is-open" : "ui-fold"} />
      </button>
      <Reveal when={open()}><pre class="tool-io"><Pieces text={p.text} /></pre></Reveal>
    </div>
  );
}

/** What kind of work a step is, by the tool's own name; the bolt stands for any other tool. */
const STEP_ICON: Readonly<Record<string, IconKey>> = {
  Bash: "state.shell", Read: "nav.file", Write: "action.edit", Edit: "action.edit", NotebookEdit: "action.edit", Glob: "nav.search", Grep: "nav.search", WebSearch: "nav.search",
  WebFetch: "nav.search", Agent: "nav.daemons", Task: "nav.daemons", Skill: "nav.quickhacks", TodoWrite: "nav.tasks", AskUserQuestion: "state.input",
};
/** Signs that stand in the log once per step or turn; they are pictures on the log itself (`--g-…`), not elements of their own. */
const LOG_SIGNS = [...new Set<IconKey>([...Object.values(STEP_ICON), "nav.quickhacks", "nav.tasks", "nav.file", "nav.fold"])];
const signVar = (name: IconKey) => `--g-${name.replace(".", "-")}`;
const logSigns = () => {
  const ink = tokenValue("text-dim");
  return { "--g-done": iconPicture("state.done", tokenValue("success")), ...Object.fromEntries(LOG_SIGNS.map((n) => [signVar(n), iconPicture(n, ink)])) };
};
const Sign = (p: { name: IconKey; class?: string }) => {
  const name = p.name, art = signVar(name); // a row's sign does not change
  return <i class={p.class ? `sign ${p.class}` : "sign"} data-icon={name} style={`--g:var(${art})`} />;
};
type StepState = "running" | "failed" | "done";
const stepOf = (c: ToolCall): StepState => (c.result === undefined ? "running" : c.isError ? "failed" : "done");
/**
 * The right end of a step's line: how long it took, what came of it, when. Calls that changed are a new
 * object and a new row, so all but `open` is said once: nothing watches it, and a long chat has hundreds of them.
 */
const stepEnd = (state: StepState, ms: number | undefined, ts: number, open: () => boolean): JSX.Element => [
  ms === undefined ? null : <span class="took">{fmtStep(ms)}</span>,
  state === "done" ? <i class="sign ui-state" data-icon="state.done" style="--g:var(--g-done)" /> : <StateIcon state={state} />,
  <span class="when">{clock(ts)}</span>, <Sign name="nav.fold" class={open() ? "ui-fold is-open" : "ui-fold"} />,
];

/** A run of tool calls: two or more fold into one line (`31 STEPS · Bash ×24 · Write ×7`), keeping the
 *  call still running, or the last one when it failed, visible; click to open the list. */
const FOLD_AT = 1;
function ToolRun(p: { calls: ToolCall[]; enter?: boolean }) {
  const [open, setOpen] = createSignal(false);
  const [unfolded, setUnfolded] = createSignal(false); // the list is made when it is first asked for
  const counts = () => {
    const m = new Map<string, number>();
    for (const c of p.calls) m.set(c.name, (m.get(c.name) ?? 0) + 1);
    return [...m.entries()].sort((a, b) => b[1] - a[1]).map(([n, k]) => (k > 1 ? `${n} ×${k}` : n)).join(" · ");
  };
  const running = () => p.calls.filter((c) => c.result === undefined);
  const errors = () => p.calls.filter((c) => c.isError).length;
  /** In view while the rest is folded: the step that runs, or the failure the run ended on. */
  const standing = () => { const r = running().slice(-1), last = p.calls[p.calls.length - 1]; return r.length ? r : last.isError ? [last] : []; };
  const took = () => { const end = Math.max(...p.calls.map((c) => c.end ?? 0)); return running().length || !end ? undefined : end - p.calls[0].ts; };
  const end = () => stepEnd(running().length ? "running" : errors() ? "failed" : "done", took(), p.calls[0].ts, open);
  return (
    <div class={`msg tools${p.enter ? " msg-enter" : ""}`}>
      <Show when={p.calls.length > FOLD_AT} fallback={<For each={p.calls}>{(c) => <Tool c={c} />}</For>}>
        <button class={`step fold ui-row${errors() ? " is-error" : ""}`} aria-expanded={open()} onClick={() => { setUnfolded(true); setOpen(!open()); }}>
          <Sign name="nav.tasks" /><b>{p.calls.length} STEPS</b><span class="sum">{counts()}</span><Show when={errors()}>{(n) => <span class="bad">{n()} failed</span>}</Show>
          {end()}
        </button>
        <Show when={!open()}><For each={standing()}>{(c) => <Tool c={c} />}</For></Show>
        <Show when={unfolded()}><Reveal when={open()}><div class="steps"><For each={p.calls}>{(c) => <Tool c={c} />}</For></div></Reveal></Show>
      </Show>
    </div>
  );
}

/** Of a long output, the words a failure begins with. */
const MOST_CAUSE = 300;
function Tool(p: { c: ToolCall }) {
  const [open, setOpen] = createSignal(false);
  const [asked, setAsked] = createSignal(false); // what it got and gave is made when it is first asked for
  const c = p.c;
  const end = stepEnd(stepOf(c), c.end === undefined ? undefined : c.end - c.ts, c.ts, open);
  const result = () => { const r = c.result ?? ""; return hasMarks(r) ? r : r.slice(0, 20_000); };
  const cause = c.isError ? withoutMarks(c.result ?? "").trim().slice(0, MOST_CAUSE) : "";
  const why = cause ? <Show when={!open()}><div class="tool-why">{cause}</div></Show> : null;
  return (
    <div class={`tool${c.isError ? " err" : ""}`}>
      <button class={`step tool-head ui-row${c.isError ? " is-error" : ""}`} aria-expanded={open()} title={c.summary} onClick={() => { setAsked(true); setOpen(!open()); }}>
        <Sign name={STEP_ICON[c.name] ?? "nav.quickhacks"} /><b>{c.name}</b><span class="sum">{c.summary}</span>
        {end}
      </button>
      {why}
      <Show when={asked()}><Reveal when={open()}>
        <pre class="tool-io"><Pieces text={JSON.stringify(c.input, null, 2) ?? ""} onZoom={setZoom} /></pre>
        <Show when={c.result !== undefined}><pre class="tool-io out"><Pieces text={result() || "(empty)"} onZoom={setZoom} /></pre></Show>
      </Reveal></Show>
    </div>
  );
}
