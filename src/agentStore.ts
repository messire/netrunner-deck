/**
 * Live state of every headless Claude pane on screen or in the tree
 * (`agent.ts` folds; this keeps one stream per pane open and the result in
 * a signal). `syncAgents` is called with the panes that run
 * `deck-server agent`; streams of panes that went away are closed.
 */
import { createSignal } from "solid-js";
import { api } from "./api";
import { clearErrors, foldLines, type AgentLive } from "./agent";
import { serverOf } from "./servers";

const [live, setLive] = createSignal<ReadonlyMap<string, AgentLive>>(new Map());
const watched = new Set<string>();
let listening: Promise<unknown> | null = null;

/**
 * Lines not applied yet. A session replays its whole stream to a new
 * window, thousands of lines from each of dozens of panes: they are folded
 * together, a frame's worth at a time, so that everything drawn from `live`
 * is drawn once for all of them and not once for each.
 */
let waiting: [pane: string, line: unknown][] = [];
const FRAME_MS = 16;

function applyWaiting() {
  const lines = waiting;
  waiting = [];
  setLive((m) => foldLines(m, lines.filter(([pane]) => watched.has(pane))));
}

function listenOnce() {
  listening ??= api.onAgent((pane, line) => {
    if (!watched.has(pane)) return;
    if (!waiting.length) setTimeout(applyWaiting, FRAME_MS);
    waiting.push([pane, line]);
  });
  return listening;
}

/** The live state of a headless pane, once its stream said anything. */
export const agentOf = (pane: string): AgentLive | undefined => live().get(pane);

/** Drop the error notes of every pane on `server` (its active account changed). */
export function clearServerErrors(server: string) {
  setLive((m) => {
    let next: Map<string, AgentLive> | null = null;
    for (const [p, a] of m) {
      if (serverOf(p) !== server) continue;
      const c = clearErrors(a);
      if (c !== a) (next ??= new Map(m)).set(p, c);
    }
    return next ?? m;
  });
}

/** Keep exactly these panes streamed. */
export async function syncAgents(panes: string[]) {
  await listenOnce();
  const want = new Set(panes);
  for (const p of want) {
    if (watched.has(p)) continue;
    watched.add(p);
    api.agentWatch(p).catch(() => watched.delete(p));
  }
  for (const p of [...watched]) {
    if (want.has(p)) continue;
    watched.delete(p);
    api.agentUnwatch(p).catch(() => {});
    setLive((m) => { if (!m.has(p)) return m; const next = new Map(m); next.delete(p); return next; });
  }
}
