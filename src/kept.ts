import { createComputed } from "solid-js";
import { createStore, reconcile, unwrap } from "solid-js/store";

/** Pure. An item of a kept list as it is now: the item itself is changed in place by the next update. */
export const snapshot = <T extends object>(item: T): T => structuredClone(unwrap(item));

/**
 * A list rebuilt on every refresh, as a store: an update changes its items in
 * place (matched by `key`), so `<For>` keeps their rows instead of building
 * them again (which would cut animations and swallow a click in progress).
 * `key` has to be in every item: without it they are matched by place, and a row turns into its neighbour (#106).
 */
export function kept<T extends object>(list: () => T[], key: keyof T & string): () => T[] {
  const [s, set] = createStore<{ list: T[] }>({ list: [] });
  // A copy: reconcile writes into the items it keeps, and others still hold the originals.
  createComputed(() => set("list", reconcile(structuredClone(list()), { key })));
  return () => s.list;
}
