import { createComputed } from "solid-js";
import { createStore, reconcile } from "solid-js/store";

/**
 * A list rebuilt on every refresh, as a store: an update changes its items in
 * place (matched by `key`), so `<For>` keeps their rows instead of building
 * them again (which would cut animations and swallow a click in progress).
 */
export function kept<T extends object>(list: () => T[], key: string): () => T[] {
  const [s, set] = createStore<{ list: T[] }>({ list: [] });
  // A copy: reconcile writes into the items it keeps, and others still hold the originals.
  createComputed(() => set("list", reconcile(structuredClone(list()), { key })));
  return () => s.list;
}
