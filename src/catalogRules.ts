/** What the screens make of the catalogue a node tells of (#142). Pure: no window, no node. */
import type { CatalogItem, Learned, LearnedShort, LearnedShow, LearnedStep, Origin, Role, RoleExport, RoleShort, Works } from "./catalog";
import { wording } from "./lexicon/copy";
import type { Limits } from "./tasks";

export type OriginKind = Origin["by"];
export interface Filter { words: string; origin: OriginKind | ""; away: boolean }
const holds = (words: string, ...texts: (string | null | undefined)[]) => { const all = texts.filter(Boolean).join("\n").toLowerCase(); return words.toLowerCase().split(/\s+/).every((w) => all.includes(w)); };
/** Out of use: put away, replaced, or deleted for good. */
export const isAway = (x: { state: CatalogItem["state"]; tombstone?: boolean }) => x.state === "archived" || x.state === "deprecated" || !!x.tombstone;

/** The roles that match, by title; those put away only when asked for. */
export const matchRoles = (all: RoleShort[], f: Filter) => all.filter((r) => (f.away || !isAway(r)) && (!f.origin || r.origin.by === f.origin) && holds(f.words, r.id, r.title, r.purpose, r.parent)).sort((a, b) => a.title.localeCompare(b.title));
/** The same of what was learned; its list does not say who made it. */
export const matchLearned = (all: LearnedShort[], f: Omit<Filter, "origin">) => all.filter((x) => (f.away || !isAway(x.item)) && holds(f.words, x.item.id, x.item.title, x.scope, ...x.signs)).sort((a, b) => a.item.title.localeCompare(b.item.title));

/** How its versions did in the tasks that used them, the newest version first. */
export function statsOf(uses: CatalogItem["uses"]): { version: number; used: number; ok: number }[] {
  const by = new Map<number, { version: number; used: number; ok: number }>();
  for (const u of uses) { const s = by.get(u.version) ?? { version: u.version, used: 0, ok: 0 }; s.used++; if (u.ok) s.ok++; by.set(u.version, s); }
  return [...by.values()].sort((a, b) => b.version - a.version);
}
/** The roles that take from this one: a change of it reaches them. */
export const childrenOf = (all: RoleShort[], id: string) => all.filter((r) => r.parent === id);

// ---- a role in fields ----

/** As the user edits it: lists are lines, numbers are text, "" is "nothing said". */
export interface RoleFields { purpose: string; instructions: string; result: string; accept: string; needs: string; prefer: string; parent: string; scope: string; may_delegate: boolean; minutes: string; attempts: string; workers: string; tokens: string }
export const LIMITS = ["minutes", "attempts", "workers", "tokens"] as const;
export const EMPTY_ROLE: Role = { purpose: "", instructions: "", result: "", accept: [], needs: [], limits: { minutes: null, attempts: null, workers: null, tokens: null }, may_delegate: false, prefer: [], parent: null, scope: null };
export const linesIn = (s: string) => s.split("\n").map((x) => x.trim()).filter(Boolean);
export const fieldsOf = (r: Role): RoleFields => ({
  purpose: r.purpose, instructions: r.instructions, result: r.result, accept: r.accept.join("\n"), needs: r.needs.join("\n"), prefer: r.prefer.join("\n"), parent: r.parent ?? "", scope: r.scope ?? "", may_delegate: r.may_delegate,
  minutes: r.limits.minutes?.toString() ?? "", attempts: r.limits.attempts?.toString() ?? "", workers: r.limits.workers?.toString() ?? "", tokens: r.limits.tokens?.toString() ?? "",
});
/** A limit is a whole number above 0, or nothing. */
export const badLimit = (f: RoleFields) => LIMITS.find((k) => f[k].trim() !== "" && !(/^\d+$/.test(f[k].trim()) && Number.isSafeInteger(+f[k]) && +f[k] > 0)) ?? null;
const roleIn = (f: RoleFields): Role => {
  const n = (s: string) => (s.trim() ? +s : null);
  const limits: Limits = { minutes: n(f.minutes), attempts: n(f.attempts), workers: n(f.workers), tokens: n(f.tokens) };
  return { purpose: f.purpose.trim(), instructions: f.instructions.trim(), result: f.result.trim(), accept: linesIn(f.accept), needs: linesIn(f.needs), prefer: linesIn(f.prefer), parent: f.parent || null, scope: f.scope.trim() || null, may_delegate: f.may_delegate, limits };
};
/** Only what the user changed goes out: what is not said is taken from the parent, and stays the parent's to change. */
export function changedRole(was: Role, f: RoleFields): Partial<Role> {
  const now = roleIn(f), before = roleIn(fieldsOf(was));
  return Object.fromEntries(Object.entries(now).filter(([k, v]) => JSON.stringify(v) !== JSON.stringify(before[k as keyof Role]))) as Partial<Role>;
}
export const goodId = (id: string) => /^[a-z0-9][a-z0-9-]{0,63}$/.test(id);
export const idFrom = (title: string) => title.toLowerCase().replace(/[^a-z0-9]+/g, "-").slice(0, 64).replace(/^-+|-+$/g, "");

/** A role somebody exported. Whatever it holds is text; the node checks it again, and it counts for nothing until a version is chosen. */
export function parseRole(text: string): RoleExport | null {
  try {
    const x = JSON.parse(text) as RoleExport;
    return x?.format === "deck-role/1" && typeof x.id === "string" && typeof x.title === "string" && x.version?.body?.kind === "role" && typeof x.version.body.purpose === "string" ? x : null;
  } catch { return null; }
}

// ---- a learned item in fields ----

/**
 * The proof of a step is the call it was seen in, of its command or, without one, of its words: what was changed was never
 * seen, so the proof goes, and what stood there brings it back. Other words beside the same command keep it.
 */
export function stepWith(s: LearnedStep, change: { text?: string; command?: string }, was?: LearnedStep): LearnedStep {
  const command = change.command === undefined ? s.command : change.command.trim() ? change.command : null, text = change.text ?? s.text, seen = was ?? s;
  return { text, command, call: command === seen.command && (command !== null || text === seen.text) ? seen.call : null };
}
/** Is it another one than the user read? Then nothing said of the one read goes for it. */
export const isMoved = (read: LearnedShow, now: LearnedShow) => read.item.revision !== now.item.revision || read.version.n !== now.version.n || read.version.hash !== now.version.hash;
/** So many are asked of a node at a time; as many as that may not be all. */
export const FOUND_MAX = 50;
export const isCut = (lists: { items: unknown[] }[]) => lists.some((l) => l.items.length >= FOUND_MAX);

/** As it goes out: no empty lines, no empty steps. */
export const learnedOut = (x: Learned): Learned => {
  const lines = (l: string[]) => l.map((s) => s.trim()).filter(Boolean);
  return {
    signs: lines(x.signs), versions: lines(x.versions), scope: x.scope?.trim() || null, facts: x.facts.filter((f) => f.text.trim()), hypotheses: lines(x.hypotheses),
    steps: x.steps.filter((s) => s.text.trim() || s.command), check: x.check, script: x.script?.trim() ? x.script : null,
  };
};

export const worksText = (x: Works) => { const w = wording.catalog.works; return x.is === "yes" ? w.yes : x.is === "no" ? w.no(x.why) : w.notTried; };
