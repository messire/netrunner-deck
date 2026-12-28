/**
 * When the chats of the nodes were written to last (the order and the colours
 * of the activity matrix): the modified times of their transcripts, asked for
 * once after a node is live and then only for the chats whose record says that
 * something happened. Servers without records are polled instead (App.tsx).
 */
import type { AgentRecord } from "./node";
import { serverOf } from "./servers";

export interface MtimeIO {
  /** By session id. */
  read: (server: string, sessions: string[]) => Promise<Record<string, number>>;
  /** By pane; `newer`: only where it is later than what is known. */
  apply: (times: ReadonlyMap<string, number>, newer: boolean) => void;
  later?: (work: () => void, ms: number) => unknown;
  now?: () => number;
}

/** Between two requests to a node; what happens within a second goes together. */
const EVERY_MS = 10_000, SOON_MS = 1000;
const MAX_IDS = 500;

interface Node { live: boolean; last: number; due: Set<string>; wakes: boolean; seen: Map<string, { session: string | null; sign: string; at: number }> }
const signOf = (r: AgentRecord) => JSON.stringify([r.session, r.status, r.last_reply?.id, r.last_reply?.at]);

export function createMtimeReads(io: MtimeIO) {
  const later = io.later ?? setTimeout, now = io.now ?? Date.now;
  const nodes = new Map<string, Node>();
  const nodeOf = (server: string) => nodes.get(server) ?? nodes.set(server, { live: false, last: -Infinity, due: new Set(), wakes: false, seen: new Map() }).get(server)!;

  function wake(server: string, node: Node) {
    if (node.wakes || !node.live || !node.due.size) return;
    node.wakes = true;
    later(() => { node.wakes = false; if (nodes.get(server) === node) ask(server, node); }, Math.max(SOON_MS, node.last + EVERY_MS - now()));
  }

  function ask(server: string, node: Node) {
    if (!node.live || !node.due.size) return;
    const panes = new Map<string, string>();
    for (const pane of node.due) { const s = node.seen.get(pane)?.session; if (s) panes.set(s, pane); }
    node.due.clear();
    node.last = now();
    const sessions = [...panes.keys()];
    for (let i = 0; i < sessions.length; i += MAX_IDS) {
      const part = sessions.slice(i, i + MAX_IDS);
      io.read(server, part).then((times) => {
        io.apply(new Map(Object.entries(times).flatMap(([s, ms]) => { const pane = panes.get(s); return pane ? [[pane, ms] as const] : []; })), false);
      }, () => {
        if (nodes.get(server) !== node) return;
        for (const s of part) node.due.add(panes.get(s)!);
        wake(server, node);
      });
    }
  }

  return {
    /** The records of these panes are others now, or gone. */
    changed(panes: Iterable<string>, recordOf: (pane: string) => AgentRecord | undefined) {
      const replied = new Map<string, number>();
      const touched = new Set<string>();
      for (const pane of panes) {
        const server = serverOf(pane), node = nodeOf(server), r = recordOf(pane), was = node.seen.get(pane);
        if (!r) { node.seen.delete(pane); node.due.delete(pane); continue; }
        const sign = signOf(r), at = r.last_reply?.at ?? 0;
        if (was?.sign === sign) continue;
        node.seen.set(pane, { session: r.session, sign, at });
        // Its turn ended with this answer: that is when it was written to last.
        if (was && r.status === "idle" && at > was.at) { replied.set(pane, at); node.due.delete(pane); continue; }
        node.due.add(pane);
        touched.add(server);
      }
      if (replied.size) io.apply(replied, true);
      for (const server of touched) wake(server, nodeOf(server));
    },
    /** These nodes are live; the others are not asked. One that is live again is asked for all of its chats. */
    live(servers: readonly string[]) {
      for (const [server, node] of nodes) if (!servers.includes(server)) node.live = false;
      for (const server of servers) {
        const node = nodeOf(server);
        if (node.live) continue;
        node.live = true;
        for (const pane of node.seen.keys()) node.due.add(pane);
        ask(server, node);
      }
    },
  };
}
