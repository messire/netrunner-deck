/**
 * Roles, what was learned, the curator, and the index of the harness (ADR 0018), as a node tells of them (`deck.role.*`,
 * `deck.learn.*`, `deck.harness.find|get|use`; Rust: `deck_catalog`, `deck_work`). Samples: `server/fixtures/orch`. A node
 * that answers `unknown_method` has none of it: the part is absent then, not empty.
 */
import type { Limits } from "./tasks";

/** Roles are `active` or `archived`. */
export type ItemState = "draft" | "validated" | "active" | "deprecated" | "archived";
export type Origin = { by: "user" } | { by: "builtin" } | { by: "agent"; task: string } | { by: "import"; task: string | null } | { by: "curator" };
/** Every change names `revision`; an older one is `conflict`. `active` 0: no version counts yet. */
export interface CatalogItem {
  v: number; id: string; kind: "role" | "learned"; title: string; active: number; last: number; revision: number; state: ItemState; why: string | null;
  pinned: boolean; tombstone: boolean; uses: { task: string; version: number; ok: boolean; at_ms: number }[];
}
export interface VersionShort { n: number; at_ms: number; origin: Origin; note: string; hash: string }
export interface Version<B> extends VersionShort { from: number | null; body: B }

export interface Role {
  purpose: string; instructions: string; result: string; accept: string[]; needs: string[]; limits: Limits; may_delegate: boolean;
  /** `<provider>` or `<provider>/<model>`, the best first. */ prefer: string[]; parent: string | null; /** A project; null: everywhere. */ scope: string | null;
}
export interface RoleShort { id: string; title: string; purpose: string; active: number; last: number; revision: number; state: ItemState; pinned: boolean; origin: Origin; parent: string | null }
/** `list`, `delete`. */
export interface RoleList { roles: RoleShort[] }
/** `show {id, version?}`, `create`, `edit`, `clone`, `import`, `pin`, `archive`, `rollback`. */
export interface RoleShow {
  item: CatalogItem; version: Version<{ kind: "role" } & Role>;
  /** With its parents worked in. */ resolved: { id: string; version: number; parents: string[]; hash: string; role: Role };
  versions: VersionShort[];
}
/** `diff {id, from, to}`. */
export interface RoleDiff { from: number; to: number; fields: { field: string; before: string; after: string }[] }
/** `export {id}`, and `role` of `import`. */
export interface RoleExport { format: "deck-role/1"; id: string; title: string; version: Version<{ kind: "role" } & Role> }

/** `call` null: a draft from material a person chose. */
export interface LearnedStep { text: string; command: string | null; call: { session: string; tool_use_id: string } | null }
export interface Learned {
  signs: string[]; versions: string[]; scope: string | null; facts: { text: string; source: string; /** From outside. */ quoted: boolean }[];
  hypotheses: string[]; steps: LearnedStep[]; check: LearnedStep | null; script: string | null;
}
export interface LearnedShort { item: CatalogItem; signs: string[]; scope: string | null; source: string; unseen_script: boolean }
/** `list`, `delete`. */
export interface LearnedList { items: LearnedShort[] }
/** `show`, `edit`, `approve` (the user's own). */
export interface LearnedShow {
  item: CatalogItem; version: Version<{ kind: "learned" } & Learned>;
  tried: { case: "fits" | "looks_alike" | "wrong_version"; ok: boolean; seen: string; at_ms: number }[];
}
/** `from {path}`; `item` null: nothing was learned, and `why`. */
export interface Learnt { item: string | null; why: string | null }

export interface Observed { tasks: number; done: number; rounds: number; /** null: not known. */ tokens: number | null }
/** `curator.get`, `curator.set` (the user's own). The figures are of today. */
export interface Curator {
  settings: { on: boolean; questions_a_day: number; tokens_a_day: number }; questions: number; tokens: number | null;
  trials: { role: string; old: number; new: number; since_ms: number; seen_old: Observed; seen_new: Observed; outcome: "running" | "taken" | "rejected" | "too_few"; why: string }[];
}

export type Works = { is: "yes" } | { is: "no"; why: string } | { is: "not_tried" };
export interface HarnessItem { id: string; kind: string; scope: string; name: string; about: string; words?: string[]; hash: string }
/** `find {words, kind?, limit?}`. */
export interface HarnessFound { items: (HarnessItem & { works: Works; score: number })[] }
/** `get {id}`, `use {id}`. */
export interface HarnessWhole { item: HarnessItem; works: Works; text: string; files: string[] }
