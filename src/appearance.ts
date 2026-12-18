/**
 * Appearance preferences: three independent choices, kept on this client only
 * (localStorage `deck.appearance`, never on a deck-server).
 *
 * - `theme`   — the visual family (src/theme/registry.ts);
 * - `mode`    — the colour mode the user asked for: dark, light or system;
 * - `lexicon` — the words Deck uses (src/lexicon); `null` = no explicit choice: the shown family's
 *   own set (`ThemeFamily.lexicon`, Netrunner's words when it names none). Only an explicit
 *   choice is stored, so picking a theme never fixes or resets the words (#40).
 *
 * Changing one never rewrites the others: each setter touches its own field.
 * What is *shown* may differ from what is *stored* (a family without the asked
 * mode falls back), and the stored preference is kept so it comes back.
 */
import { createSignal } from "solid-js";
import { DEFAULT_THEME, ID_PATTERN } from "./theme/contract";
import { registry } from "./theme/registry";

export type ModePreference = "dark" | "light" | "system";
export type LexiconId = "netrunner" | "standard" | "zen";

export interface Appearance {
  theme: string;
  mode: ModePreference;
  /** `null`: not chosen; the family's own set is shown (`lexiconOf`). */
  lexicon: LexiconId | null;
}

export const APPEARANCE_KEY = "deck.appearance";
export const APPEARANCE_VERSION = 1;
const LEXICONS: readonly LexiconId[] = ["netrunner", "standard", "zen"];

/** No saved choice: today's Deck — Netrunner, dark, the family's words (Netrunner's). */
export const DEFAULT_APPEARANCE: Readonly<Appearance> = Object.freeze({ theme: DEFAULT_THEME, mode: "dark", lexicon: null });
/** The set shown when neither the user nor the family names one. */
export const FALLBACK_LEXICON: LexiconId = "netrunner";
/** Whether a string is a registered lexicon id. */
export const isLexiconId = (x: unknown): x is LexiconId => typeof x === "string" && (LEXICONS as readonly string[]).includes(x);
/**
 * The set to show: the explicit choice, else the shown family's own (`familyLexicon`, e.g. Classic's
 * Standard), else Netrunner's words. Pure.
 */
export const lexiconOf = (a: Pick<Appearance, "lexicon">, familyLexicon?: string): LexiconId =>
  a.lexicon ?? (isLexiconId(familyLexicon) ? familyLexicon : FALLBACK_LEXICON);

/** Every colour-mode preference, in the order a screen offers them. */
export const MODES: readonly ModePreference[] = ["dark", "light", "system"];
const ID = ID_PATTERN;

/**
 * Brings an older record up to APPEARANCE_VERSION. v1 is the first; a record
 * without `v` is read as v1. A newer record than this Deck knows is read
 * field by field as far as it matches (nothing is written back until a change).
 */
export function migrate(r: Record<string, unknown>): Record<string, unknown> {
  return r;
}

/**
 * Reads a stored record field by field: a bad or missing field takes its
 * default, the good ones are kept. The theme id is only checked for shape here;
 * whether such a family exists is the theme registry's question (an unknown
 * id is kept, so a later Deck that has the family shows it again).
 */
export function parseAppearance(raw: string | null | undefined): Appearance {
  let v: Record<string, unknown> = {};
  try {
    const parsed = raw ? JSON.parse(raw) : null;
    if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) v = migrate(parsed as Record<string, unknown>);
  } catch { /* corrupt: defaults */ }
  const pick = <T extends string>(x: unknown, ok: readonly T[], d: T): T => (typeof x === "string" && (ok as readonly string[]).includes(x) ? (x as T) : d);
  return {
    theme: typeof v.theme === "string" && ID.test(v.theme) ? v.theme : DEFAULT_APPEARANCE.theme,
    mode: pick(v.mode, MODES, DEFAULT_APPEARANCE.mode),
    lexicon: isLexiconId(v.lexicon) ? v.lexicon : null,
  };
}

export function serializeAppearance(a: Appearance): string {
  // No `lexicon` key while nothing is chosen: the family's own set follows the family.
  return JSON.stringify({ v: APPEARANCE_VERSION, theme: a.theme, mode: a.mode, ...(a.lexicon ? { lexicon: a.lexicon } : {}) });
}

function storage(): Storage | null { try { return localStorage; } catch { return null; } }

function load(): Appearance { return parseAppearance(storage()?.getItem(APPEARANCE_KEY)); }

const [appearance, setAppearanceRaw] = createSignal<Appearance>(load());

/** The stored preferences (reactive). */
export { appearance };

/** The lexicon set shown now (reactive): the explicit choice, else the shown family's own. */
export const shownLexicon = (): LexiconId => {
  const a = appearance();
  return lexiconOf(a, registry.shownFamily(a.theme)?.lexicon);
};

function save(next: Appearance) {
  setAppearanceRaw(next);
  try { storage()?.setItem(APPEARANCE_KEY, serializeAppearance(next)); } catch { /* storage unavailable */ }
}

export const setThemePreference = (theme: string) => { if (ID.test(theme)) save({ ...appearance(), theme }); };
export const setModePreference = (mode: ModePreference) => { if (MODES.includes(mode)) save({ ...appearance(), mode }); };
export const setLexiconPreference = (lexicon: LexiconId) => { if (LEXICONS.includes(lexicon)) save({ ...appearance(), lexicon }); };
/** Back to the defaults for appearance only; nothing else Deck stores is touched. */
export const resetAppearance = () => save({ ...DEFAULT_APPEARANCE });

/** Tests: re-read storage. */
export function reloadAppearance() { setAppearanceRaw(load()); }

/**
 * Another window of this Deck wrote the record (a `storage` event: it never
 * fires in the window that wrote). Each field is taken over on its own: a
 * field that did not change keeps its value (and its readers do not re-run),
 * the others follow. `key === null` is `localStorage.clear()`: defaults.
 * Returns whether anything changed. Pure apart from the signal.
 */
export function takeStorageEvent(key: string | null, newValue: string | null): boolean {
  if (key !== null && key !== APPEARANCE_KEY) return false;
  const next = parseAppearance(key === null ? null : newValue);
  const cur = appearance();
  if (next.theme === cur.theme && next.mode === cur.mode && next.lexicon === cur.lexicon) return false;
  setAppearanceRaw(next);
  return true;
}

if (typeof window !== "undefined" && typeof window.addEventListener === "function") {
  const onStorage = (e: StorageEvent) => { takeStorageEvent(e.key, e.newValue); };
  window.addEventListener("storage", onStorage);
  if (import.meta.hot) import.meta.hot.dispose(() => window.removeEventListener("storage", onStorage));
}
