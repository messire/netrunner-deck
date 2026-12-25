/**
 * The lexicon provider. Deck has registered lexicon sets (`sets/`); the active
 * one is the stored appearance choice (`appearance().lexicon`, or the family's own set). `lexicon` and
 * `wording` (copy.ts) look their value up in the active set on every read, so
 * a label read inside JSX, a memo or an effect follows a switch at once,
 * without a restart or a remount. Never copy a label into a module-level
 * constant: it would keep the words of the set active at import.
 */
import { createMemo, createRoot } from "solid-js";
import { shownLexicon, type LexiconId } from "../appearance";
import { netrunner } from "./sets/netrunner";
import { standard } from "./sets/standard";
import { zen } from "./sets/zen";
import type { CellState } from "../orchestra";
import { buildTerms, countIn, daemonStateIn, nounIn, runStateIn, type EntityKey, type Terms, type Vocabulary } from "./terms";

export type { EntityKey, VerbKey, Terms, Vocabulary } from "./terms";
export { plural } from "./terms";

/** Every lexicon set Deck has. Adding one: docs/lexicon.md. */
export const LEXICON_SETS: { readonly [K in LexiconId]: Vocabulary } = { netrunner, standard, zen };
export const LEXICON_IDS = Object.keys(LEXICON_SETS) as LexiconId[];

/** Built once per set, on first use. */
export function cached<T>(build: (id: LexiconId) => T): (id: LexiconId) => T {
  const done = new Map<LexiconId, T>();
  return (id) => {
    if (!done.has(id)) done.set(id, build(id));
    return done.get(id)!;
  };
}

/** The terms of one set (pure: does not follow the choice). */
export const lexiconFor = cached((id) => buildTerms(LEXICON_SETS[id] ?? LEXICON_SETS.netrunner));

/**
 * The active set's id (reactive). A memo with plain equality over the explicit
 * choice, or, while there is none, the shown family's own set (Classic: Standard):
 * a theme or mode switch re-runs this memo alone, and a reader of the words only
 * when the set really changes.
 */
const activeId = createRoot(() => createMemo((): LexiconId => {
  const id = shownLexicon();
  return Object.hasOwn(LEXICON_SETS, id) ? id : "netrunner";
}));
export const activeLexicon = (): LexiconId => activeId();

const own = (o: unknown, k: PropertyKey) => !!o && typeof o === "object" && Object.hasOwn(o, k);

/**
 * A read-only view of `root()` that resolves every property path on access.
 * Nested objects are views too, and a function is a stand-in that calls the
 * active set's function, so keeping `lexicon.sections` or `wording.title.links`
 * in a variable still follows the choice. Only a string copied out stays put.
 *
 * Edge cases, on purpose: an array (`lexicon.protectedTerms`) is returned as
 * the set has it, a snapshot of that set (no set has an array that differs).
 * A view is a Proxy: `JSON.stringify` and `{ ...view }` read it like a plain
 * object, `structuredClone` refuses it. To keep or send words, take a plain
 * snapshot with `lexiconFor(id)` / `wordingFor(id)`; `lexicon.test.ts` checks
 * that no source clones a view.
 */
export function live<T extends object>(root: () => T): T {
  const views = new Map<string, object>();
  const calls = new Map<string, (...a: unknown[]) => unknown>();
  const at = (path: readonly PropertyKey[]) => path.reduce<unknown>((o, k) => (o as Record<PropertyKey, unknown>)?.[k], root()) as Record<PropertyKey, unknown>;
  const wrap = (o: Record<PropertyKey, unknown>, k: PropertyKey, path: readonly PropertyKey[]): unknown => {
    const v = o[k];
    if (!own(o, k)) return v;
    const next = [...path, k];
    const key = next.map(String).join("\u0000");
    if (typeof v === "function") {
      if (!calls.has(key)) calls.set(key, (...a: unknown[]) => (at(next) as unknown as (...a: unknown[]) => unknown)(...a));
      return calls.get(key);
    }
    return v && typeof v === "object" && !Array.isArray(v) ? view(next, key) : v;
  };
  const view = (path: readonly PropertyKey[], key: string): object => {
    if (!views.has(key)) {
      views.set(key, new Proxy({}, {
        get: (_t, k) => wrap(at(path), k, path),
        has: (_t, k) => k in at(path),
        ownKeys: () => Reflect.ownKeys(at(path)),
        getOwnPropertyDescriptor: (_t, k) => {
          const o = at(path);
          return own(o, k) ? { configurable: true, enumerable: true, writable: false, value: wrap(o, k, path) } : undefined;
        },
        set: () => false,
        defineProperty: () => false,
        deleteProperty: () => false,
      }));
    }
    return views.get(key)!;
  };
  return view([], "") as T;
}

/** The active set's terms: `lexicon.sections.runs`, `lexicon.actions.run.resume`. */
export const lexicon: Terms = live(() => lexiconFor(activeLexicon()));

/** `3 runs`, `1 identity`: a counted entity inside a sentence, in the active set. */
export const count = (n: number, key: EntityKey) => countIn(lexiconFor(activeLexicon()), n, key);

/** The entity's word for that many, without the number, in the active set. */
export const noun = (n: number, key: EntityKey) => nounIn(lexiconFor(activeLexicon()), n, key);

/** How a run's reported status is shown. A status Deck does not know keeps its own name. */
export const runState = (status: string): string => runStateIn(lexiconFor(activeLexicon()), status);

/** How a chat's state (`stateOf`, orchestra.ts) is shown: the matrix, its legend, the bookmarks. */
export const chatState = (s: CellState): string => ({
  run: lexicon.states.executing, input: lexicon.states.inputRequired, failed: lexicon.states.failed, idle: lexicon.states.standby, unknown: lexicon.states.unknown,
})[s];

/** How a daemon's state is shown. */
export const daemonState = (state: string): string => daemonStateIn(lexiconFor(activeLexicon()), state);
