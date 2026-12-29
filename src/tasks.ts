/**
 * Tasks that outlive a session, and the policy (ADR 0018), as a node tells of them (`deck.task.*`, `deck.policy.*`; Rust:
 * `deck_work`). Samples: `server/fixtures/orch`. A node that answers `unknown_method` has none of it or has it switched
 * off: the part is absent then, not empty. What a policy hides is left out and not counted.
 */
import type { HoldState } from "./constructs";

/** From the least to the most strict; none at all is something else: nothing is limited. */
export type DataClass = "public" | "internal" | "private";
export type TaskAt = "queued" | "starting" | "running" | "held" | "waiting" | "interrupted" | "done" | "failed" | "cancelled";
/** `account` null: the machine's login; `model` null: the usual one. */
export interface Choice { provider: string; account: string | null; model: string | null }
export interface Limits { minutes: number | null; attempts: number | null; workers: number | null; tokens: number | null }

/** Why it does not go on; `what` says it for a person. */
export interface TaskWait { on: "account" | "user" | "room" | "steps" | "review" | "tree" | "effect" | "limit" | "outside"; what: string; until_ms: number | null; looks: number }
export interface Attempt {
  n: number; pane: string; session: string; provider: string; account?: string; model?: string;
  role?: { id: string; version: number; hash: string }; /** The hash of its kit. */ kit?: string; since_ms: number; ended_ms?: number;
}
export interface TaskShort {
  id: string; title: string; at: TaskAt; parent: string | null; cwd: string; class: DataClass | null; created_ms: number; moved_ms: number;
  wait: TaskWait | null; /** The last one, also when it is over. */ attempt: Attempt | null; children: number; effects_open: number;
}
/** `list`. */
export interface TaskList { tasks: TaskShort[]; now_ms: number }

export type EffectKind = "push" | "pr" | "merge" | "publish" | "deploy" | "tool";
export type EffectTarget =
  | { at: "ref"; remote: string; name: string }
  | { at: "head"; repo: string; branch: string }
  | { at: "number"; repo: string; number: number }
  | { at: "package"; name: string; version: string }
  | { at: "named"; name: string };
/** Something done outside the worktree. `unknown`: it began, and nobody saw a clear end. */
export interface Effect {
  id: string; kind: EffectKind; target: EffectTarget | null; state: "begun" | "refused" | "done" | "unknown" | "not_done";
  attempt: string; tool: string; digest: string; at_ms: number; ended_ms: number | null; proof: string | null;
}

export interface PlanStep { id: string; title: string; task: string; role?: string; after: string[]; writes: boolean; review?: { of: string; required: boolean } }
export interface Plan { steps: PlanStep[]; limits: Limits }

export type Proof = { kind: "place"; file: string; line: number } | { kind: "command"; command: string; output: string } | { kind: "artifact"; path: string; sha256: string };
export interface Finding { text: string; blocks: boolean; proof: Proof }
/** `tree`: the state of the worktree it is about; for another one it is stale. */
export interface Review { id: string; by: string; session: string; at_ms: number; verdict: "passed" | "changes" | "unable"; tree: string; findings: Finding[] }

export interface Task {
  v: number; id: string; /** Every change names it; an older one is `conflict`. */ rev: number;
  title: string; goal: string; limits: Limits; accept: string[]; class?: DataClass; rules?: PolicyRules; policy_digest?: string;
  cwd: string; worktree?: string; parent?: string; children: string[]; plan?: Plan;
  at: TaskAt; created_ms: number; moved_ms: number; priority?: number; wait?: TaskWait; attempt?: Attempt;
  effects_open: string[]; effects: Effect[]; reviews: Review[];
  switches: { at_ms: number; from: Choice; to: Choice; why: string }[];
  next?: string; result?: string;
  /** The role its attempts take, by its id. */ role?: string; /** Asked for by name: never replaced. */ fixed?: Choice;
  /** The commit it began on. */ base?: string; /** So long its attempts worked, but for the one of now. */ worked_ms?: number;
}
/** `show`, and whatever changes one task: `open`, `plan`, `note`, `effect`, `review`, `done`, `cancel`, `handover`. */
export interface TaskShow { task: Task; children: TaskShort[] }
/** `handover`; `to` null: the server picks. */
export interface Handover { id: string; rev: number; to: Choice | null; why: string }

/** `route {id}`: where it would go now, and why not elsewhere. */
export type Routed = { rejected: { choice: Choice; why: string }[] } & (
  | { way: "pick"; choice: Choice; why: string[] }
  | { way: "wait"; until_ms: number | null; on: Choice[]; why: string[] }
  | { way: "never"; why: string[] });

/** `kit {id}`. */
export interface TaskKit {
  kit: { attempt: string; provider: string; model: string | null; items: { id: string; kind: string; hash: string; instead_of: string | null }[]; missing: { id: string; why: string }[]; hash: string } | null;
}

/** A hold of a task: named as a bot's (`Hold`), with whose it is in `subject`. */
export interface TaskHold {
  id: string; subject: { of: "task"; task: string; attempt: string } | { of: "bot"; bot: string; task: string | null; run: string };
  kind: "call" | "question" | "limit"; tool: string; call: Record<string, unknown>; cwd: string | null; digest: string; rule: string; risk: string;
  advice: string | null; consequence: string | null; at_ms: number; state: HoldState; seq: number; text: string | null; until_ms: number | null;
}
/** `holds {id?}` and `hold.answer`: the open ones. */
export interface TaskHolds { holds: TaskHold[] }
/** `hold.answer`, the user's own. `id`: the task. It holds only for this `seq`. */
export interface TaskHoldAnswer { id: string; hold: string; seq: number; answer: "allow_once" | "decline" | "reply" | "later"; text?: string; until_ms?: number }

// ---- the policy ----

export type PolicyWord = "allow" | "ask" | "deny";
/** One level; what is not there is not limited by it. An effect that is not named asks. */
export interface PolicyRules {
  data?: DataClass; providers?: string[]; accounts?: string[]; models?: string[]; nodes?: string[]; tools?: string[];
  effects?: Partial<Record<EffectKind, PolicyWord>>; /** Branches a push needs no question for. */ push?: string[];
  network?: PolicyWord; questions?: "card" | "hold";
}
export interface PolicyFile { v: number; rev: number; node?: PolicyRules; workspaces?: Record<string, PolicyRules>; projects: Record<string, PolicyRules> }
/** `get` and `set`. `none`: there is no file, nothing is limited. `broken`: all that it may limit is denied. */
export interface PolicyShown { state: "none" | "read" | "broken"; why: string | null; file: PolicyFile | null }
/** `set`, the user's own; neither project nor workspace: the node. `rules` null: nothing about it any more. */
export interface PolicySet { rev: number; project?: string | null; workspace?: string | null; rules: PolicyRules | null }
/** `check`. */
export type Decision = { decision: "allowed"; raise?: DataClass } | { decision: "denied"; why: string; instead: string | null } | { decision: "ask"; rule: string; risk: string };
