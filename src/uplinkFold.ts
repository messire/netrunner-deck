/**
 * Which entries of UPLINK are folded. An entry is one pull: its node and its id, never its branch, so two
 * pulls of one branch fold apart, and a refresh or a new entry above changes nothing. Everything is open at
 * first, so only the folded ones are kept.
 */
export type Folded = ReadonlySet<string>;

const KEY = "deck.uplink.entries";
/** More than a log holds: a key of an entry that went on another window does not stay for ever. */
const KEPT = 500;

export const entryKey = (node: string, id: string): string => JSON.stringify([node, id]);

/** Pure. The entry turned over. */
export function toggled(folded: Folded, key: string): Folded {
  const next = new Set(folded);
  if (!next.delete(key)) next.add(key);
  return next;
}

/** Pure. These entries all folded, or all open; what is not among them stays as it is. */
export function withAll(folded: Folded, keys: readonly string[], fold: boolean): Folded {
  const next = new Set(folded);
  for (const k of keys) if (fold) next.add(k); else next.delete(k);
  return next;
}

/** Pure. What was stored, whatever it is now. */
export function readFolded(raw: string | null): Folded {
  try {
    const v: unknown = JSON.parse(raw ?? "[]");
    return new Set(Array.isArray(v) ? v.filter((k): k is string => typeof k === "string") : []);
  } catch { return new Set(); }
}
/** Pure. The latest of them, to be stored. */
export const writeFolded = (folded: Folded): string => JSON.stringify([...folded].slice(-KEPT));

export const loadFolded = (): Folded => { try { return readFolded(localStorage.getItem(KEY)); } catch { return new Set(); } };
export const saveFolded = (folded: Folded) => { try { localStorage.setItem(KEY, writeFolded(folded)); } catch { /* per-viewer convenience only */ } };
