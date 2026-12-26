import { createEffect, createMemo, createSignal, on, onCleanup } from "solid-js";
import { api } from "./api";
import { chatBot, moveConstruct, relayed, type Broken, type Call, type ChatBot, type Construct, type ConstructNode, type Hold, type HoldAnswer, type HoldState, type ListSays, type RelayJob } from "./constructs";
import { blockOf, decisionsOf, settle, type Block, type Decision, type Settled } from "./decisions";
import { unknownMethod } from "./ice";
import { sourceError } from "./sources";
import { tagId, type ServerView } from "./servers";

const EVERY = 2500;
/** A node too old for this is asked again now and then: it may have been updated. */
const OLD_EVERY = 60_000;
const NODES_EVERY = 45_000;
/** So long the others wait for one node to say what it can (#110). */
const NODE_ANSWERS = 5_000;

export const constructCall: Call = (node, method, params) => api.machine<any>(node, `deck.construct.${method}`, params);

/** An older server says less: no `broken`, no `chats`, nothing of ADR 0016. */
interface ListReply extends Omit<Partial<ListSays>, "seq" | "now_ms"> { seq: number; now_ms: number; same?: boolean; bots?: Construct[]; broken?: Broken[]; chats?: ChatBot[]; relays?: RelayJob[] }
/** What only a newer server tells, as an older one has it. */
const PLAIN = { features: [] as string[], holds: [] as Hold[], archived: 0, migration: null, ice: true };

/** What a server says in `waiting` of a bot with an open question, for a Deck that knows no holds (ADR 0016). This one shows them. */
const FOR_OLD_DECKS = "held: needs a newer Deck";
const read = (b: Construct): Construct => (b.waiting === FOR_OLD_DECKS ? { ...b, waiting: null } : b);

/** `null` when `p` is not there after `ms`; its own error counts as such. */
const within = <T>(p: Promise<T>, ms: number) => new Promise<T | null>((ok, no) => { const t = setTimeout(() => ok(null), ms); p.then((v) => { clearTimeout(t); ok(v); }, (e) => { clearTimeout(t); no(e); }); });

/** A node as it answered: its chats apart, still without the names of their tabs. */
type Told = ConstructNode & { chats: ChatBot[] };

/** The requests to one node while it is linked: the same id linked again is a new link, and answers to the old one count for nothing. */
interface Link { /** What the last answer was; `null`: ask for everything. */ seq: number | null; nextAt: number; busy: boolean; /** Something changed while it was asked: ask once more. */ again: boolean }

/** A question that is no longer what the user read. */
export class Unanswered extends Error { constructor(readonly why: Block) { super(why); } }

/** Asks every linked deck-server for its bots, all the time: they live without this window, and it is their way to each other. */
export function createConstructs(p: { servers: () => ServerView[]; askMove: (id: string, from: string, to: string) => Promise<void>; /** The name of a chat's tab; `null`: it is closed. */ chatName: (pane: string) => string | null }) {
  const [heard, setNodes] = createSignal<Told[]>([]);
  // A chat's card has the name of its tab, whenever that changes, and goes with it.
  const nodes = createMemo(() => heard().map(({ chats, ...n }): ConstructNode => ({ ...n, bots: [...n.bots, ...chats.flatMap((c) => { const pane = tagId(n.id, c.pane_id), name = p.chatName(pane); return name === null || !c.jobs.length ? [] : [chatBot(c, pane, name)]; })] })));
  const deck = `deck-${Math.random().toString(36).slice(2)}`;
  const links = new Map<string, Link>();
  const shown = () => p.servers().filter((s) => s.kind === "deck-server");
  const view = (id: string) => shown().find((s) => s.id === id);
  const offline = (id: string) => view(id)?.status.state === "offline";
  const change = (id: string, f: (n: Told) => Told) => setNodes((all) => all.map((n) => (n.id === id ? f(n) : n)));

  const poll = async (id: string) => {
    const link = links.get(id), s = view(id);
    if (!link || !s) return;
    // Back again, it may have been updated: it is asked at once.
    if (s.status.state === "offline") { link.nextAt = 0; change(id, (n) => (n.error !== null ? n : { ...n, error: s.status.error ?? "offline" })); return; }
    if (link.busy || link.nextAt > Date.now()) return;
    link.busy = true; link.again = false;
    const current = () => links.get(id) === link;
    try {
      const r = await constructCall(id, "list", { relay: true, since: link.seq }) as ListReply;
      if (!current()) return;
      const at = Date.now();
      link.seq = r.seq;
      // An answer that was on its way when the node went down does not bring it back.
      change(id, (n) => ({ ...n, at, error: offline(id) ? n.error : null, old: false, skew: r.now_ms - at, bots: r.same ? n.bots : (r.bots ?? []).map(read), broken: r.same ? n.broken : r.broken ?? [], chats: r.chats ?? [], ice: r.ice !== false,
        ...(r.same ? {} : { features: r.features ?? [], holds: Array.isArray(r.holds) ? r.holds : [], archived: r.archived ?? 0, migration: r.migration ?? null }) }));
      for (const job of r.relays ?? [])
        void relayed({ call: constructCall, source: id, deck, job, nodes: nodes(), move: async (bot, from, to) => { await p.askMove(bot, from, to); return constructCall(to, "get", { id: bot }); } }).catch(() => { /* its server is gone: the agent hears that there */ });
    } catch (e) {
      if (!current()) return;
      const text = String(e), down = offline(id);
      if (unknownMethod(text)) { link.nextAt = down ? 0 : Date.now() + OLD_EVERY; change(id, (n) => ({ ...n, old: true, error: down ? n.error : null, bots: [], broken: [], chats: [], ...PLAIN })); }
      // It starts: not lost.
      else if (!text.includes("not_ready") && !/are starting/.test(text)) change(id, (n) => ({ ...n, error: sourceError(e) }));
      link.seq = null;
    } finally {
      link.busy = false;
      if (link.again && current()) void poll(id);
    }
  };

  // One telling at a time counts (#110): a newer one makes an older one hold its tongue, wherever that is.
  let round = 0;
  const said = new Map<string, unknown>(), telling = new Map<string, Promise<unknown>>();
  /** Every node hears what the others can run: its agents choose from that. */
  const publish = async () => {
    const mine = ++round, list = shown();
    const about = await Promise.all(list.map(async (s) => {
      const base = { name: s.name, remote: !!s.remote };
      try {
        // A slow one is told as it last was.
        const node = await within(constructCall(s.id, "node", {}), NODE_ANSWERS) ?? said.get(s.id);
        if (!node) return { ...base, online: false, reason: "it did not answer in time" };
        said.set(s.id, node);
        return { ...base, online: true, node };
      } catch (e) { return { ...base, online: false, reason: unknownMethod(String(e)) ? "its deck-server is too old for bots" : sourceError(e) }; }
    }));
    if (mine !== round) return;
    for (const id of said.keys()) if (!list.some((s) => s.id === id)) said.delete(id);
    await Promise.all(list.map(async (s, i) => {
      if (!about[i].online) return;
      // What an older telling still has on its way arrives first.
      await telling.get(s.id);
      if (mine !== round) return;
      const sent = within(constructCall(s.id, "nodes", { nodes: about.map((a, j) => ({ ...a, here: i === j })) }), NODE_ANSWERS).catch(() => {});
      telling.set(s.id, sent);
      await sent;
      if (telling.get(s.id) === sent) telling.delete(s.id);
    }));
  };

  const refresh = () => shown().forEach((s) => void poll(s.id));
  const timer = setInterval(refresh, EVERY);
  const slow = setInterval(() => void publish(), NODES_EVERY);
  let told = "";
  createEffect(() => {
    const now = shown();
    // The nodes follow the linked servers; one that is down keeps what it said last.
    setNodes((had) => now.map((s) => ({ ...(had.find((n) => n.id === s.id) ?? { id: s.id, at: null, error: null, old: false, bots: [], broken: [], chats: [], skew: 0, ...PLAIN }), name: s.name })));
    for (const id of links.keys()) if (!now.some((s) => s.id === id)) links.delete(id);
    for (const { id } of now) if (!links.has(id)) links.set(id, { seq: null, nextAt: 0, busy: false, again: false });
    refresh();
    // A node that came or went is news for the others.
    const key = now.map((s) => `${s.id}:${s.status.state}`).join();
    if (key !== told) { told = key; void publish(); }
  });
  onCleanup(() => { clearInterval(timer); clearInterval(slow); links.clear(); round++; });

  /** One command on a bot; the list is read again at once, or right after the answer it waits for. */
  const act = async (node: string, method: string, params: Record<string, unknown>) => {
    try { return await constructCall(node, method, params); } finally { const link = links.get(node); if (link?.busy) link.again = true; else void poll(node); }
  };
  const move = async (id: string, from: string, to: string) => {
    const target = nodes().find((n) => n.id === to);
    try { await moveConstruct(constructCall, id, from, to, target?.name ?? to); } finally { refresh(); }
  };

  // ---- decisions (#121) ----
  const decisions = createMemo(() => decisionsOf(nodes()));
  const [settled, setSettled] = createSignal<Settled[]>([]);
  /** Ids this Deck answered; with their `seq` those that must not go out twice before the list says so. */
  const mine = new Set<string>(), sent = new Set<string>();
  const stateOf = (id: string, state: HoldState) => setSettled((all) => all.map((s) => (s.d.id === id ? { ...s, state } : s)));
  createEffect(on([nodes, decisions] as const, ([now], had) => {
    const before = settled(), next = settle(before, had?.[1] ?? [], now, mine, Date.now());
    if (next === before) return;
    setSettled(next);
    // Another Deck answered it, or its bot took it back: the node knows which.
    for (const s of next) if (!before.includes(s) && !s.mine)
      constructCall(s.d.node, "hold.list", { id: s.d.botId, state: "all" }).then((r: { holds: Hold[] }) => { const h = r.holds.find((x) => x.bot === s.d.botId && x.id === s.d.hold!.id); if (h) stateOf(s.d.id, h.state); }).catch(() => { /* the row says only that it is over */ });
  }));
  /**
   * One answer to one question as the user read it. Throws an `Unanswered` when it is not that any more: nothing goes out then.
   */
  const answer = async (d: Decision, a: Pick<HoldAnswer, "answer" | "text" | "until_ms">) => {
    const key = `${d.id}#${d.hold!.seq}`;
    if (sent.has(key)) return;
    const block = blockOf(d, nodes());
    if (block) throw new Unanswered(block);
    sent.add(key);
    // Put off is not settled: whoever does that later is another matter.
    if (a.answer !== "later") mine.add(d.id);
    try {
      const params: HoldAnswer = { id: d.botId, hold: d.hold!.id, seq: d.hold!.seq, version: d.version, ...a };
      await act(d.node, "hold.answer", { ...params });
    } catch (e) {
      sent.delete(key); mine.delete(d.id);
      const code = /already_answered|not_found|stale/.exec(String(e))?.[0];
      throw code ? new Unanswered(code === "stale" ? "changed" : "gone") : e;
    }
  };
  return { nodes, act, move, refresh, decisions, settled, answer };
}
export type Constructs = ReturnType<typeof createConstructs>;
