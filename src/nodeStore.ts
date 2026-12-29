/**
 * The state of every connected node in signals (docs/adr/0017-node-sync.md):
 * its status, its tree and a record per chat, fed by the Rust side, which has
 * all of it without the network; and the one stream of the chat on screen.
 *
 * What is read by one pane depends on that pane's record alone, so a change
 * of one of thousands of chats redraws that one. Events are applied together,
 * a frame's worth at a time, and each is confirmed after that: the Rust side
 * sends the next one of a node only then, with all that changed meanwhile.
 */
import { batch, createSignal, untrack, type Signal } from "solid-js";
import { api } from "./api";
import { clearErrors, commandsOf, emptyAgent, foldChat, liveOf, modelsOf, withChat, type AgentLive, type ChatLive } from "./agent";
import { createLiveKeep, type LiveKeep } from "./liveTree";
import { changedPanes, foldNode, sameStatus, wholeNode, type AgentRecord, type ChatEvent, type Directory, type News, type NodeEvent, type NodeStatus, type NodeView, type NodeWhole, type Told } from "./node";
import type { Tree } from "./api";
import { serverOf, splitId, tagId } from "./servers";

export interface NodeIO {
  state: () => Promise<NodeWhole[]>;
  ack: (server: string, n: number) => Promise<unknown>;
  told: (server: string, items: Told[]) => Promise<unknown>;
  dir: (server: string, hash: string) => Promise<Directory>;
  /** Reads the input of an open request that came without it; the record brings it. */
  ask: (pane: string, request: string) => Promise<unknown>;
  chatOpen: (pane: string) => Promise<number>;
  chatClose: (gen: number) => Promise<unknown>;
  chatAck: (gen: number, n: number) => Promise<unknown>;
  onNode: (cb: (e: NodeEvent) => void) => Promise<unknown>;
  onChat: (cb: (e: ChatEvent) => void) => Promise<unknown>;
}

const FRAME_MS = 16;
const RETRY_MS = 3000;
/** Longer than an older server's list takes to come again. */
const POLLED_MS = 20_000;
const EMPTY: unknown[] = [];
const quietly = (work: Promise<unknown>) => { work.catch(() => {}); };

/** A signal per key, made when it is first read. */
function cells<T>() {
  const all = new Map<string, Signal<T | undefined>>();
  const of = (key: string) => {
    let c = all.get(key);
    if (!c) all.set(key, (c = createSignal<T | undefined>()));
    return c;
  };
  return { get: (key: string) => of(key)[0](), set: (key: string, v: T | undefined) => { of(key)[1](() => v); } };
}

export function createNodeStore(io: NodeIO, later: (work: () => void, ms: number) => unknown = setTimeout) {
  /** What the signals below show. */
  const views = new Map<string, NodeView>();
  const statuses = cells<NodeStatus>(), trees = cells<Tree | null>(), news = cells<readonly News[]>(), records = cells<AgentRecord>();
  const opened = new Set<(panes: string[]) => void>(), touched = new Set<(panes: string[]) => void>();
  const keeps = new Map<string, LiveKeep>();
  const keepOf = (server: string) => keeps.get(server) ?? keeps.set(server, createLiveKeep()).get(server)!;

  // ---- nodes ----------------------------------------------------------------

  /** `changed`: the panes whose record is another; without it every one is compared. */
  function show(server: string, next: NodeView | undefined, changed = changedPanes(views.get(server), next)) {
    const was = views.get(server);
    if (next) views.set(server, next); else { views.delete(server); keeps.delete(server); }
    batch(() => {
      if (!sameStatus(was?.status, next?.status)) statuses.set(server, next?.status);
      if (was?.tree !== next?.tree) trees.set(server, next?.tree);
      if (was?.news !== next?.news) news.set(server, next?.news);
      for (const pane of changed) {
        const r = next?.agents.get(pane);
        records.set(pane, r);
        if (!r) toldOpened.delete(pane);
        // Errors that are over are not the next ones, which may say the same.
        if (dismissedPanes.has(pane) && !(r && errorsOf(baseOf(r)))) { dismissedPanes.delete(pane); dismissed.set(pane, undefined); }
      }
      if (next?.tree && was?.tree !== next.tree && toldOpened.size) forgetOpened(next);
    });
    if (changed.length) for (const cb of touched) cb(changed);
    if (next?.status.state === "live") complete(next, was?.status.state === "live" ? changed : [...next.agents.keys()]);
  }

  /** Requests whose input is on its way. */
  const reading = new Set<string>();
  /** Reads the requests that came without their input (Deck's copy does not keep it), so that they can be answered. */
  function complete(v: NodeView, panes: string[]) {
    for (const pane of panes) for (const k of v.agents.get(pane)?.asks ?? []) {
      const key = `${pane} ${k.request_id}`;
      if (!k.more || reading.has(key)) continue;
      reading.add(key);
      io.ask(pane, k.request_id).then(() => { reading.delete(key); }, () => later(() => {
        reading.delete(key);
        // Still open and still without it: once more.
        const now = views.get(v.server);
        if (now?.status.state === "live") complete(now, [pane]);
      }, RETRY_MS));
    }
  }

  /** The Rust side told what it knows (`true`), or it has no nodes at all; null: not yet. */
  const [known, setKnown] = createSignal<boolean | null>(null);

  let waiting: NodeEvent[] = [];
  let due = false;
  let loading: Promise<void> | null = null;

  /** Opened panes that were told of: a whole state repeats those of an event that was not confirmed yet. */
  const toldOpened = new Set<string>();
  function tellOpened(e: { server: string; opened?: string[] }) {
    const panes = (e.opened ?? []).map((p) => tagId(e.server, p)).filter((p) => !toldOpened.has(p));
    if (!panes.length) return;
    for (const p of panes) toldOpened.add(p);
    for (const cb of opened) cb(panes);
  }

  /** A pane that left the tree is a new one when it comes again. */
  function forgetOpened(v: NodeView) {
    const there = new Set(v.tree?.panes.map((p) => p.pane_id));
    for (const p of toldOpened) if (serverOf(p) === v.server && !there.has(p) && !v.agents.has(p)) toldOpened.delete(p);
  }

  /** Applies one; false: something before it is missing. */
  function apply(e: NodeEvent): boolean {
    const next = foldNode(views.get(e.server), e, keepOf(e.server));
    if (next === "gap") return false;
    if (next === "old") return true;
    show(e.server, next, Object.keys(e.agents ?? {}).map((p) => tagId(e.server, p)));
    tellOpened(e);
    return true;
  }

  function flush() {
    due = false;
    if (loading) return; // applied over what is being read
    const events = waiting;
    waiting = [];
    let whole = true;
    // Its server was connected anew: the stream of the chat on screen ended with the connection before.
    if (events.some((e) => e.n === 1 && views.has(e.server) && ofShown(e.server))) ended();
    try { batch(() => { for (const e of events) whole = apply(e) && whole; }); } finally {
      for (const e of events) quietly(io.ack(e.server, e.n));
    }
    if (!whole) void load();
    if (events.some((e) => ofShown(e.server))) reopen();
  }

  /** Reads all of it: at the start, and when an event was missed. */
  function load(tries = 5): Promise<void> {
    loading ??= io.state().then((all) => {
      loading = null;
      // What came meanwhile is in there already up to its number.
      const at = new Map(all.map((w) => [w.server, w.n]));
      const past = waiting.filter((e) => e.n <= (at.get(e.server) ?? 0));
      waiting = waiting.filter((e) => !past.includes(e));
      for (const e of past) quietly(io.ack(e.server, e.n));
      const anew = (server: string, n: number) => ofShown(server) && (views.get(server)?.n ?? 0) > n;
      if (all.some((w) => anew(w.server, w.n)) || past.some((e) => e.n === 1 && anew(e.server, 0))) ended();
      batch(() => {
        for (const w of all) { show(w.server, wholeNode(w, keepOf(w.server))); tellOpened(w); }
        flush();
        setKnown(true);
      });
      reopen();
      // (A first event may be of a connection made after this state was read, nothing tells: once more.)
      if (past.some((e) => e.n === 1)) void load();
    }, (e) => {
      loading = null;
      // (A Rust side from before the nodes: its servers are polled.)
      if (tries > 1 && !/not found/i.test(String(e))) later(() => void load(tries - 1), RETRY_MS); else setKnown(false);
    });
    return loading;
  }

  let started: Promise<void> | null = null;
  /** Follows the nodes: the events first, then all there is. */
  const start = () => (started ??= Promise.all([
    io.onNode((e) => { waiting.push(e); if (!due) { due = true; later(flush, FRAME_MS); } }),
    io.onChat(hear),
  ]).then(() => load()));

  /** These servers are connected; the others are forgotten. */
  function keep(servers: readonly string[]) {
    const now = new Set(servers);
    for (const s of [...views.keys()]) if (!now.has(s)) {
      show(s, undefined);
      for (const p of toldOpened) if (serverOf(p) === s) toldOpened.delete(p);
      if (ofShown(s)) ended();
    }
    if (started && servers.some((s) => !views.has(s))) void load();
  }

  // ---- directories ------------------------------------------------------------

  const dirs = cells<unknown[]>();
  const asked = new Set<string>();
  function dirOf(server: string, hash: string | null | undefined): unknown[] {
    if (!hash) return EMPTY;
    const key = `${server}|${hash}`;
    const had = dirs.get(key);
    if (!had && !asked.has(key)) {
      asked.add(key);
      io.dir(server, hash).then((d) => dirs.set(key, d.items ?? []), () => {
        // Not there for now: asked for again when it is read, and a little later (the empty list makes those who read it look again).
        later(() => { asked.delete(key); dirs.set(key, undefined); }, RETRY_MS * 3);
        dirs.set(key, EMPTY);
      });
    }
    return had ?? EMPTY;
  }

  // ---- the chat on screen -------------------------------------------------------

  const [shown, setShown] = createSignal<string | null>(null);
  const [chat, setChat] = createSignal<ChatLive | undefined>();
  let wanted: string | null = null;
  const ofShown = (server: string) => wanted !== null && serverOf(wanted) === server;
  /** The number of its events; 0 until the Rust side said it. */
  let gen = 0;
  /** The chat that is being opened: one at a time, so that the Rust side opens them in the order they were asked for. */
  let opening: string | null = null;
  /** Its server was linked anew meanwhile: what is being opened may be of the link before. */
  let outdated = false;
  /** Events that came before that number. */
  let early: ChatEvent[] = [];

  function hear(e: ChatEvent) {
    try {
      if (gen && e.gen === gen) { setChat((c) => foldChat(c, e.older, e.lines)); return; }
      if (opening !== null && tagId(e.server, e.pane_id) === opening) { early.push(e); return; }
      // Left open by a page that was here before this one.
      if (!wanted) quietly(io.chatClose(e.gen));
    } finally { later(() => quietly(io.chatAck(e.gen, e.n)), FRAME_MS); }
  }

  /** The stream ended with the link to its server. */
  function ended() { gen = 0; outdated = opening !== null; }

  function open() {
    const pane = wanted;
    if (pane === null || opening !== null) return;
    gen = 0; early = []; opening = pane; outdated = false;
    io.chatOpen(pane).then((g) => {
      opening = null;
      // Another one came on screen meanwhile (or none): that one is next.
      if (pane !== wanted) { early = []; if (wanted) open(); else quietly(io.chatClose(g)); return; }
      if (outdated) { open(); return; }
      gen = g;
      const mineOnly = early.filter((e) => e.gen === g);
      early = [];
      batch(() => { for (const e of mineOnly) setChat((c) => foldChat(c, e.older, e.lines)); });
    }, (e) => {
      opening = null; early = [];
      if (pane !== wanted) { open(); return; }
      setChat({ older: false, live: { ...emptyAgent(), linkError: String(e) } });
      later(() => { if (pane === wanted) reopen(); }, RETRY_MS);
    });
  }
  /** Its server may be there now. */
  const reopen = () => { if (!gen) open(); };

  /** Follows this chat in detail and no other any more; what still comes of the one before is dropped. */
  function showChat(pane: string | null) {
    if (pane === wanted) return;
    const before = gen;
    batch(() => {
      if (wanted) leave(wanted);
      wanted = pane; gen = 0;
      setShown(pane); setChat(undefined);
    });
    if (pane) open(); else if (before) quietly(io.chatClose(before));
  }

  /** Chats of older servers that left the screen, as their stream had them last: their list is older than that until it comes again. */
  const lefts = cells<{ of: AgentRecord; live: AgentLive }>();
  function leave(pane: string) {
    untrack(() => {
      const c = chat(), of = records.get(pane), live = c?.older && c.live.epoch ? agentOf(pane) : undefined;
      if (!of || !live) return;
      const left = { of, live };
      lefts.set(pane, left);
      later(() => { if (untrack(() => lefts.get(pane)) === left) lefts.set(pane, undefined); }, POLLED_MS);
    });
  }

  // ---- what the rest of Deck reads ---------------------------------------------

  /** Error notes the user need not see any more, by pane: the account they were about is not the active one now. */
  const dismissed = cells<string>();
  const dismissedPanes = new Set<string>();
  const errorsOf = (a: AgentLive) => a.notes.filter((n) => n.kind === "error").map((n) => n.text).join("\n");

  /** These errors, of this turn: the next one may end on the same words. */
  const signOf = (r: AgentRecord | undefined, a: AgentLive) => { const errors = errorsOf(a); return errors && `${r?.failed_turn?.id ?? ""}\n${errors}`; };

  const lives = new WeakMap<AgentRecord, AgentLive>();
  const baseOf = (r: AgentRecord): AgentLive => {
    let a = lives.get(r);
    if (!a) lives.set(r, (a = liveOf(r)));
    return a;
  };
  /** The chat on screen as it was last put together, and what of. */
  let last: { of: unknown[]; live: AgentLive | undefined } = { of: [], live: undefined };

  /** What is known of a headless chat; undefined: nothing yet. */
  function agentOf(pane: string): AgentLive | undefined {
    const r = records.get(pane);
    const on = shown() === pane;
    if (!r && !on) return undefined;
    const base = r && baseOf(r);
    const off = base && errorsOf(base) ? dismissed.get(pane) : undefined;
    const quiet = base && off && off === signOf(r, base) ? clearErrors : (a: AgentLive) => a;
    if (!on) {
      const left = lefts.get(pane);
      return left && left.of === r && statuses.get(serverOf(pane))?.state === "older" ? left.live : base && quiet(base);
    }
    const server = serverOf(pane), c = chat(), state = statuses.get(server)?.state;
    const commands = dirOf(server, r?.dirs?.commands), models = dirOf(server, r?.dirs?.models);
    const of = [r, c, state, commands, models, off];
    if (of.length === last.of.length && of.every((x, i) => x === last.of[i])) return last.live;
    let live = withChat(base, c, state === undefined || state === "older");
    if (live && !c?.older) live = { ...live, commands: commandsOf(commands), models: modelsOf(models) };
    last = { of, live: live && quiet(live) };
    return last.live;
  }

  /** The record's own word on a pane, as the server has it. */
  const recordOf = (pane: string) => records.get(pane);
  /** The same, for one who is told of every change (`onRecords`). */
  const peekRecord = (pane: string) => views.get(serverOf(pane))?.agents.get(pane);

  /** Every model some chat can choose, over all nodes. */
  function modelNames(): string[] {
    const hashes = new Map<string, [server: string, hash: string]>();
    for (const v of views.values()) for (const r of v.agents.values()) if (r.dirs?.models) hashes.set(`${v.server}|${r.dirs.models}`, [v.server, r.dirs.models]);
    const names = [...hashes.values()].flatMap(([server, hash]) => modelsOf(dirOf(server, hash)));
    const here = shown();
    return [...new Set([...names, ...((here ? agentOf(here)?.models : null) ?? [])].map((m) => m.value))];
  }

  /** The active account of `server` changed: what its chats said of the one before is over. */
  function clearServerErrors(server: string) {
    batch(() => {
      for (const [pane, r] of views.get(server)?.agents ?? []) { const sign = signOf(r, baseOf(r)); if (sign) { dismissedPanes.add(pane); dismissed.set(pane, sign); } }
      if (wanted && splitId(wanted).server === server) setChat((c) => c && { ...c, live: clearErrors(c.live) });
    });
  }

  return {
    start, keep, known, showChat, agentOf, recordOf, peekRecord, modelNames, clearServerErrors,
    statusOf: statuses.get,
    treeOf: trees.get,
    newsOf: (server: string): readonly News[] => news.get(server) ?? [],
    /** The user knows of these. */
    told: (server: string, items: Told[]) => { if (items.length) quietly(io.told(server, items)); },
    /** These panes have another record, or none any more. */
    onRecords: (cb: (panes: string[]) => void) => { touched.add(cb); return () => { touched.delete(cb); }; },
    onOpened: (cb: (panes: string[]) => void) => { opened.add(cb); return () => { opened.delete(cb); }; },
  };
}

/** This window's. */
export const nodes = createNodeStore({
  state: api.nodeState, ack: api.nodeAck, told: api.nodeTold, dir: api.nodeDir, ask: api.nodeAsk,
  chatOpen: api.chatOpen, chatClose: api.chatClose, chatAck: api.chatAck, onNode: api.onNode, onChat: api.onChat,
});
export const { agentOf } = nodes;
