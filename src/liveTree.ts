/**
 * A node's tree that changes in place where only a state did (docs/adr/0017-node-sync.md).
 *
 * Of thousands of chats a few change their status every moment, and hardly
 * ever where they stand. So what changes often (`OFTEN`) is read from a signal
 * of its own item, and the tree stays the same object: who reads one chat's
 * status is run again for that chat, and whatever is built of the tree (the
 * index, the forest, who started whom) only when a name, a place or an id
 * changed.
 */
import { createSignal, type Signal } from "solid-js";
import { patchTree, type AgentRecord, type Keep, type TaggedPatch } from "./node";
import type { Tree } from "./api";

type Item = object;
type Lists = Required<Pick<Tree, "workspaces" | "tabs" | "panes" | "agents" | "roles">>;
type List = keyof Lists;

/** The fields read from a signal. Any other that changes makes a new item, and a new tree. */
const OFTEN: { readonly [K in List]: readonly string[] } = {
  workspaces: ["agent_status", "focused", "active_tab_id", "tokens"],
  tabs: ["agent_status", "focused"],
  panes: ["agent_status", "focused", "title", "tokens"],
  agents: ["agent_status", "focused", "title", "tokens"],
  roles: ["failed"],
};
const LISTS = Object.keys(OFTEN) as List[];
const idOf = (list: List, x: Item) => (x as Record<string, string>)[list === "workspaces" ? "workspace_id" : list === "tabs" ? "tab_id" : "pane_id"];

const same = (a: unknown, b: unknown) => a === b || (typeof a === "object" && typeof b === "object" && JSON.stringify(a) === JSON.stringify(b));

type Often = Record<string, unknown>;
/** `raw`: the fields its item was made of. */
interface Kept { item: Item; raw: Often; often: Signal<Often> }

export interface LiveKeep extends Keep {
  /** How many items were made: a test counts the work with it. */
  made: () => number;
}

/** One node's keep: its items live as long as it does, or their ids. */
export function createLiveKeep(): LiveKeep {
  const kept = Object.fromEntries(LISTS.map((l) => [l, new Map<string, Kept>()])) as Record<List, Map<string, Kept>>;
  let made = 0;

  /** The item of these fields: the one that is there with its signal set, or a new one when more than that changed. */
  function keep(list: List, now: Item): Item {
    const id = idOf(list, now), fields = OFTEN[list], x = now as Record<string, unknown>;
    const often = Object.fromEntries(fields.map((k) => [k, x[k]]));
    const was = kept[list].get(id);
    if (was) {
      const [read, write] = was.often;
      const stands = [...new Set([...Object.keys(was.raw), ...Object.keys(x)])].every((k) => fields.includes(k) || same(was.raw[k], x[k]));
      // (An item of the tree before may be read still: it shows the state there is.)
      write((o) => (fields.every((k) => same(o[k], often[k])) ? o : often));
      if (!stands) { was.raw = x; was.item = make(now, fields, read); }
      return was.item;
    }
    const cell = createSignal<Often>(often);
    const item = make(now, fields, cell[0]);
    kept[list].set(id, { item, raw: x, often: cell });
    return item;
  }
  function make(now: Item, fields: readonly string[], read: () => Often): Item {
    made++;
    const item = { ...now };
    for (const k of fields) Object.defineProperty(item, k, { enumerable: true, configurable: true, get: () => read()[k] });
    return item;
  }

  /** The tree that is shown now, while its items are the kept ones. */
  let current: Tree | null = null;

  function whole(t: Tree): Tree {
    const next: Tree = { ...t };
    let stands = !!current && !!t.roles === !!current.roles && t.orchestra === current.orchestra && same(t.orchestras, current.orchestras);
    for (const list of LISTS) {
      const now = t[list] as Item[] | undefined;
      const ids = new Set(now?.map((x) => idOf(list, x)));
      for (const id of [...kept[list].keys()]) if (!ids.has(id)) kept[list].delete(id);
      if (!now) continue;
      const items = now.map((x) => keep(list, x));
      const was = current?.[list] as Item[] | undefined;
      const unchanged = !!was && was.length === items.length && was.every((x, i) => x === items[i]);
      (next as Record<List, unknown>)[list] = unchanged ? was : items;
      stands &&= unchanged;
    }
    return (current = stands ? current! : next);
  }

  function patch(was: Tree, p: TaggedPatch): Tree {
    const lists: Partial<Record<List, Item[]>> = {};
    let stands = !p.placed;
    for (const list of LISTS) {
      for (const id of p.removed[list] ?? []) { kept[list].delete(id); stands = false; }
      const changed = (p.lists[list] as Item[] | undefined)?.flatMap((x) => {
        const had = kept[list].get(idOf(list, x))?.item, now = keep(list, x);
        return now === had ? [] : [now];
      });
      if (changed?.length) { lists[list] = changed; stands = false; }
    }
    return (current = stands ? was : patchTree(was, { ...p, lists: lists as TaggedPatch["lists"] }));
  }

  return {
    whole, patch,
    agents: (was, changed) => {
      const map = was as Map<string, AgentRecord>;
      for (const [pane, r] of changed) if (r) map.set(pane, r); else map.delete(pane);
      return map;
    },
    made: () => made,
  };
}
