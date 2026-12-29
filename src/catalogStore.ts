import { createEffect, createMemo, createSignal, on, onCleanup } from "solid-js";
import type { Curator, LearnedList, RoleList } from "./catalog";
import { dataOf, refused, type Part } from "./orch";
import type { Ask } from "./taskStore";

const EVERY = 20_000;
export interface CatalogNode { id: string; name: string; roles: Part<RoleList>; learned: Part<LearnedList>; curator: Part<Curator>; /** Can its harness be searched? */ index: Part<true> }
export type CatalogPart = "roles" | "learned" | "curator" | "index";
const PARTS: readonly CatalogPart[] = ["roles", "learned", "curator", "index"];
const ASKING = { is: "asking" } as const;

/** Roles, what was learned, the curator and the index of every node given, each part for itself: a node may have one and not the other. */
export function createCatalog(p: { nodes: () => { id: string; name: string }[]; ask: Ask }) {
  const shown = createMemo(p.nodes, undefined, { equals: (a, b) => JSON.stringify(a) === JSON.stringify(b) });
  const [nodes, setNodes] = createSignal<CatalogNode[]>([], { equals: (a, b) => JSON.stringify(a) === JSON.stringify(b) });
  const ASKS: Record<CatalogPart, (id: string) => Promise<unknown>> = {
    roles: (id) => p.ask<RoleList>(id, "role.list"), learned: (id) => p.ask<LearnedList>(id, "learn.list"), curator: (id) => p.ask<Curator>(id, "learn.curator.get"),
    // Words are missing, the method is there.
    index: (id) => p.ask(id, "harness.find", { words: "", limit: 1 }).then(() => true, (e) => { if (/invalid_params/.test(String(e))) return true; throw e; }),
  };
  /** The newest question of each part; an answer to an older one counts for nothing. */
  const newest = new Map<string, number>(), out = new Set<string>();
  let n = 0;
  const load = async (id: string, part: CatalogPart) => {
    const key = `${id}|${part}`, mine = ++n;
    newest.set(key, mine); out.add(key);
    const put = (f: (had: Part<unknown>) => Part<unknown>) => { if (newest.get(key) !== mine) return; out.delete(key); setNodes((all) => all.map((x) => (x.id === id ? { ...x, [part]: f(x[part]) } : x))); };
    try { const data = await ASKS[part](id); put(() => ({ is: "here", data })); } catch (e) { put((had) => refused(had, e)); }
  };
  const again = (id: string, parts: readonly CatalogPart[] = PARTS) => Promise.all(parts.map((x) => load(id, x)));
  createEffect(on(shown, (now) => {
    setNodes((had) => now.map((s) => ({ ...(had.find((x) => x.id === s.id) ?? { roles: ASKING, learned: ASKING, curator: ASKING, index: ASKING }), id: s.id, name: s.name })));
    now.forEach((s) => void again(s.id));
  }));
  // A slow node is not asked over again while it still answers.
  const timer = setInterval(() => shown().forEach((s) => PARTS.forEach((x) => { if (!out.has(`${s.id}|${x}`)) void load(s.id, x); })), EVERY);
  onCleanup(() => { clearInterval(timer); newest.clear(); });
  /** The nodes that have a part; one that has not is not there at all. */
  const having = (part: CatalogPart) => nodes().filter((x) => dataOf<unknown>(x[part]) !== undefined);
  /** Is there something to show of a part: what a node has of it, or why it did not say. */
  const offers = (part: CatalogPart) => nodes().some((x) => x[part].is === "here" || x[part].is === "lost");
  return { nodes, having, offers, again };
}
export type Catalog = ReturnType<typeof createCatalog>;
