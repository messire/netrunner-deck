/**
 * What Deck builds of the servers' trees, each once for everyone: the joined
 * tree, the part in the chosen scope, their indexes and who started whom. All
 * of it depends on names, places and ids; what changes every moment (a
 * status, a title) changes inside the trees' items (liveTree.ts) and builds
 * none of this again.
 */
import { createMemo } from "solid-js";
import type { Tree } from "./api";
import { filterTree, joinTrees } from "./servers";
import { buildForest, crewOf, indexTree, ownersOf, sessionsOf } from "./tree";

export function createDeckTree(p: {
  /** The connected servers, in order; undefined: not known yet. */
  servers: () => readonly string[] | undefined;
  treeOf: (server: string) => Tree | undefined;
  /** One server, or null: all. */
  scope: () => string | null;
}) {
  const parts = createMemo<Tree[] | undefined>(() => {
    const ids = p.servers();
    const trees = (ids ?? []).map(p.treeOf).filter((t): t is Tree => !!t);
    return trees.length || (ids && !ids.length) ? trees : undefined;
  }, undefined, { equals: (a, b) => a === b || (!!a && !!b && a.length === b.length && a.every((t, i) => t === b[i])) });
  const fullTree = createMemo<Tree | undefined>(() => { const all = parts(); return all && joinTrees(all); });
  /** What the deck shows: ALL servers or the one picked on the tab. */
  const tree = createMemo(() => filterTree(fullTree(), p.scope()));
  // Two trees, two indexes; one while everything is shown (the same tree then).
  const fullIndex = createMemo(() => indexTree(fullTree()));
  const treeIndex = createMemo(() => (tree() === fullTree() ? fullIndex() : indexTree(tree())));
  // Orchestrators (ADR 0011): who started whom, over every connected server.
  const forest = createMemo(() => buildForest(fullTree()));
  const owners = createMemo(() => ownersOf(forest()));
  const sessions = createMemo(() => sessionsOf(forest()));
  /** Every session under `pane`. */
  const crew = (pane: string) => crewOf(sessions(), pane);
  return { fullTree, tree, fullIndex, treeIndex, forest, owners, crew };
}
