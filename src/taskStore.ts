import { createEffect, createSignal, onCleanup } from "solid-js";
import { unknownMethod } from "./ice";
import type { ServerView } from "./servers";
import { sourceError } from "./sources";
import type { TaskNode } from "./taskRules";
import type { TaskHold, TaskHoldAnswer, TaskHolds, TaskList } from "./tasks";

const EVERY = 4000;
/** A node without tasks is asked again now and then: they may have been switched on. */
const ABSENT_EVERY = 60_000;

export type Ask = <T>(node: string, method: string, params?: Record<string, unknown>) => Promise<T>;
interface Link { nextAt: number; busy: boolean; again: boolean; /** It has said whether it has tasks. */ heard: boolean }

/** The tasks of every linked deck-server that has them; the others are not in `nodes`. One that does not answer keeps what it said last. */
export function createTasks(p: { servers: () => ServerView[]; ask: Ask }) {
  const [nodes, setNodes] = createSignal<TaskNode[]>([], { equals: (a, b) => JSON.stringify(a) === JSON.stringify(b) });
  /** Nodes that never said whether they have tasks: nothing is known of them, which is not "none". */
  const [unheard, setUnheard] = createSignal<{ id: string; name: string; why: string }[]>([], { equals: (a, b) => JSON.stringify(a) === JSON.stringify(b) });
  const silent = (s: ServerView, why: string) => { if (!links.get(s.id)?.heard) setUnheard((all) => [...all.filter((x) => x.id !== s.id), { id: s.id, name: s.name, why }].sort((a, b) => a.id.localeCompare(b.id))); };
  const heard = (link: Link, id: string) => { link.heard = true; setUnheard((all) => all.filter((x) => x.id !== id)); };
  const links = new Map<string, Link>();
  const shown = () => p.servers().filter((s) => s.kind === "deck-server");
  const poll = async (id: string) => {
    const link = links.get(id), s = shown().find((x) => x.id === id);
    if (!link || !s) return;
    if (s.status.state === "offline") { link.nextAt = 0; silent(s, s.status.error ?? "offline"); setNodes((all) => all.map((n) => (n.id === id ? { ...n, error: n.error ?? s.status.error ?? "offline" } : n))); return; }
    if (link.busy) { link.again = true; return; }
    if (link.nextAt > Date.now()) return;
    link.busy = true; link.again = false;
    const current = () => links.get(id) === link && shown().find((x) => x.id === id)?.status.state !== "offline";
    try {
      const [list, holds] = await Promise.all([p.ask<TaskList>(id, "task.list"), p.ask<TaskHolds>(id, "task.holds")]);
      if (!current()) return;
      heard(link, id);
      const ahead = list.now_ms - Date.now();
      setNodes((all) => {
        const had = all.find((n) => n.id === id)?.skew;
        // The way of an answer is not the clock's: a small difference moves nothing on the screen.
        const node: TaskNode = { id, name: s.name, error: null, skew: had !== undefined && Math.abs(ahead - had) < 3000 ? had : ahead, tasks: list.tasks, holds: holds.holds };
        return shown().flatMap((x) => (x.id === id ? [node] : all.filter((n) => n.id === x.id)));
      });
    } catch (e) {
      if (!current()) return;
      if (unknownMethod(String(e))) { heard(link, id); link.nextAt = Date.now() + ABSENT_EVERY; setNodes((all) => all.filter((n) => n.id !== id)); }
      else { silent(s, sourceError(e)); setNodes((all) => all.map((n) => (n.id === id ? { ...n, error: sourceError(e) } : n))); }
    } finally {
      link.busy = false;
      if (link.again && current()) void poll(id);
    }
  };
  createEffect(() => {
    const now = shown();
    for (const id of links.keys()) if (!now.some((s) => s.id === id)) links.delete(id);
    for (const { id } of now) if (!links.has(id)) links.set(id, { nextAt: 0, busy: false, again: false, heard: false });
    setNodes((had) => had.flatMap((n) => { const s = now.find((x) => x.id === n.id); return s ? [{ ...n, name: s.name }] : []; }));
    setUnheard((had) => had.filter((x) => now.some((s) => s.id === x.id)));
    now.forEach((s) => void poll(s.id));
  });
  const timer = setInterval(() => shown().forEach((s) => void poll(s.id)), EVERY);
  onCleanup(() => { clearInterval(timer); links.clear(); });

  /** One command; the list is read again at once. */
  const act = async <T>(node: string, method: string, params: Record<string, unknown>) => { try { return await p.ask<T>(node, method, params); } finally { void poll(node); } };
  /** The user's word on a question as it was read: its `seq` goes with it, and the node refuses an older one. */
  const answer = (node: string, hold: TaskHold, a: Pick<TaskHoldAnswer, "answer" | "text" | "until_ms">) => {
    if (hold.subject.of !== "task") throw new Error("not a question of a task");
    return act<TaskHolds>(node, "task.hold.answer", { id: hold.subject.task, hold: hold.id, seq: hold.seq, ...a });
  };
  return { nodes, unheard, act, answer };
}
export type Tasks = ReturnType<typeof createTasks>;
