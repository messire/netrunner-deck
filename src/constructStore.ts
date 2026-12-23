import { createEffect, createSignal, onCleanup } from "solid-js";
import { api } from "./api";
import { moveConstruct, relayed, type Call, type Construct, type ConstructNode, type RelayJob } from "./constructs";
import type { ServerView } from "./servers";
import { unknownMethod } from "./ice";
import { sourceError } from "./sources";

const EVERY = 2500;
/** A node too old for this is asked again now and then: it may have been updated. */
const OLD_EVERY = 60_000;
const NODES_EVERY = 45_000;

export const constructCall: Call = (node, method, params) => api.machine<any>(node, `deck.construct.${method}`, params);

interface ListReply { seq: number; same?: boolean; now_ms: number; bots?: Construct[]; relays?: RelayJob[] }

/** Asks every linked deck-server for its bots, all the time: they live without this window, and it is their way to each other. */
export function createConstructs(p: { servers: () => ServerView[]; askMove: (id: string, from: string, to: string) => Promise<void> }) {
  const [nodes, setNodes] = createSignal<ConstructNode[]>([]);
  const deck = `deck-${Math.random().toString(36).slice(2)}`;
  const seqs = new Map<string, number>(), nextAt = new Map<string, number>(), busy = new Set<string>();
  const shown = () => p.servers().filter((s) => s.kind === "deck-server");
  const change = (id: string, f: (n: ConstructNode) => ConstructNode) => setNodes((all) => all.map((n) => (n.id === id ? f(n) : n)));
  // The nodes follow the linked servers; one that is down keeps what it said last.
  createEffect(() => {
    const now = shown();
    setNodes((had) => now.map((s) => ({ ...(had.find((n) => n.id === s.id) ?? { id: s.id, at: null, error: null, old: false, bots: [], skew: 0 }), name: s.name })));
    for (const id of [...seqs.keys()]) if (!now.some((s) => s.id === id)) seqs.delete(id);
  });

  const poll = async (s: ServerView) => {
    if (busy.has(s.id) || (nextAt.get(s.id) ?? 0) > Date.now()) return;
    if (s.status.state === "offline") { change(s.id, (n) => (n.error !== null ? n : { ...n, error: s.status.error ?? "offline" })); return; }
    busy.add(s.id);
    try {
      const r = await constructCall(s.id, "list", { relay: true, since: seqs.get(s.id) ?? null }) as ListReply;
      const at = Date.now();
      seqs.set(s.id, r.seq);
      change(s.id, (n) => ({ ...n, at, error: null, old: false, skew: r.now_ms - at, bots: r.same ? n.bots : r.bots ?? [] }));
      for (const job of r.relays ?? [])
        void relayed({ call: constructCall, source: s.id, deck, job, nodes: nodes(), move: async (id, from, to) => { await p.askMove(id, from, to); return constructCall(to, "get", { id }); } }).catch(() => { /* its server is gone: the agent hears that there */ });
    } catch (e) {
      const text = String(e);
      if (unknownMethod(text)) { nextAt.set(s.id, Date.now() + OLD_EVERY); change(s.id, (n) => ({ ...n, old: true, error: null, bots: [] })); }
      // It starts: not lost.
      else if (!text.includes("not_ready") && !/are starting/.test(text)) change(s.id, (n) => ({ ...n, error: sourceError(e) }));
      seqs.delete(s.id);
    } finally { busy.delete(s.id); }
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

  const refresh = () => shown().forEach((s) => void poll(s));
  const timer = setInterval(refresh, EVERY);
  const slow = setInterval(() => void publish(), NODES_EVERY);
  let told = "";
  createEffect(() => {
    refresh();
    // A node that came or went is news for the others.
    const key = shown().map((s) => `${s.id}:${s.status.state}`).join();
    if (key !== told) { told = key; void publish(); }
  });
  onCleanup(() => { clearInterval(timer); clearInterval(slow); });

  /** One command on a bot; the list is read again at once. */
  const act = async (node: string, method: string, params: Record<string, unknown>) => {
    try { return await constructCall(node, method, params); } finally { void poll(shown().find((s) => s.id === node)!); }
  };
  const move = async (id: string, from: string, to: string) => {
    const name = nodes().find((n) => n.id === to)?.name ?? to;
    try { await moveConstruct(constructCall, id, from, to, name); } finally { refresh(); }
  };
  return { nodes, act, move, refresh };
}
export type Constructs = ReturnType<typeof createConstructs>;
