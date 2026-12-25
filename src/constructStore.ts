import { createEffect, createMemo, createSignal, onCleanup } from "solid-js";
import { api } from "./api";
import { chatBot, moveConstruct, relayed, type Broken, type Call, type ChatBot, type Construct, type ConstructNode, type RelayJob } from "./constructs";
import { unknownMethod } from "./ice";
import { sourceError } from "./sources";
import { tagId, type ServerView } from "./servers";

const EVERY = 2500;
/** A node too old for this is asked again now and then: it may have been updated. */
const OLD_EVERY = 60_000;
const NODES_EVERY = 45_000;

export const constructCall: Call = (node, method, params) => api.machine<any>(node, `deck.construct.${method}`, params);

interface ListReply { seq: number; same?: boolean; now_ms: number; bots?: Construct[]; /** An older server does not say. */ broken?: Broken[]; /** Chats that wake themselves; an older server does not say. */ chats?: ChatBot[]; relays?: RelayJob[] }

/** A node as it answered: its chats apart, still without the names of their tabs. */
type Told = ConstructNode & { chats: ChatBot[] };

/** The requests to one node while it is linked: the same id linked again is a new link, and answers to the old one count for nothing. */
interface Link { /** What the last answer was; `null`: ask for everything. */ seq: number | null; nextAt: number; busy: boolean; /** Something changed while it was asked: ask once more. */ again: boolean }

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
      change(id, (n) => ({ ...n, at, error: offline(id) ? n.error : null, old: false, skew: r.now_ms - at, bots: r.same ? n.bots : r.bots ?? [], broken: r.same ? n.broken : r.broken ?? [], chats: r.chats ?? [] }));
      for (const job of r.relays ?? [])
        void relayed({ call: constructCall, source: id, deck, job, nodes: nodes(), move: async (bot, from, to) => { await p.askMove(bot, from, to); return constructCall(to, "get", { id: bot }); } }).catch(() => { /* its server is gone: the agent hears that there */ });
    } catch (e) {
      if (!current()) return;
      const text = String(e), down = offline(id);
      if (unknownMethod(text)) { link.nextAt = down ? 0 : Date.now() + OLD_EVERY; change(id, (n) => ({ ...n, old: true, error: down ? n.error : null, bots: [], broken: [], chats: [] })); }
      // It starts: not lost.
      else if (!text.includes("not_ready") && !/are starting/.test(text)) change(id, (n) => ({ ...n, error: sourceError(e) }));
      link.seq = null;
    } finally {
      link.busy = false;
      if (link.again && current()) void poll(id);
    }
  };

  /** Every node hears what the others can run: its agents choose from that. */
  const publish = async () => {
    const list = shown();
    const about = await Promise.all(list.map(async (s) => {
      try { return { name: s.name, online: true, remote: !!s.remote, node: await constructCall(s.id, "node", {}) }; }
      catch (e) { return { name: s.name, online: false, remote: !!s.remote, reason: unknownMethod(String(e)) ? "its deck-server is too old for bots" : sourceError(e) }; }
    }));
    await Promise.all(list.map((s, i) => about[i].online && constructCall(s.id, "nodes", { nodes: about.map((a, j) => ({ ...a, here: i === j })) }).catch(() => {})));
  };

  const refresh = () => shown().forEach((s) => void poll(s.id));
  const timer = setInterval(refresh, EVERY);
  const slow = setInterval(() => void publish(), NODES_EVERY);
  let told = "";
  createEffect(() => {
    const now = shown();
    // The nodes follow the linked servers; one that is down keeps what it said last.
    setNodes((had) => now.map((s) => ({ ...(had.find((n) => n.id === s.id) ?? { id: s.id, at: null, error: null, old: false, bots: [], broken: [], chats: [], skew: 0 }), name: s.name })));
    for (const id of links.keys()) if (!now.some((s) => s.id === id)) links.delete(id);
    for (const { id } of now) if (!links.has(id)) links.set(id, { seq: null, nextAt: 0, busy: false, again: false });
    refresh();
    // A node that came or went is news for the others.
    const key = now.map((s) => `${s.id}:${s.status.state}`).join();
    if (key !== told) { told = key; void publish(); }
  });
  onCleanup(() => { clearInterval(timer); clearInterval(slow); links.clear(); });

  /** One command on a bot; the list is read again at once, or right after the answer it waits for. */
  const act = async (node: string, method: string, params: Record<string, unknown>) => {
    try { return await constructCall(node, method, params); } finally { const link = links.get(node); if (link?.busy) link.again = true; else void poll(node); }
  };
  const move = async (id: string, from: string, to: string) => {
    const name = nodes().find((n) => n.id === to)?.name ?? to;
    try { await moveConstruct(constructCall, id, from, to, name); } finally { refresh(); }
  };
  return { nodes, act, move, refresh };
}
export type Constructs = ReturnType<typeof createConstructs>;
