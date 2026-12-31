/**
 * What `health_view` answers: `server/crates/deck-health/src/view.rs` and the
 * shapes it takes from `wire.rs`, in TypeScript. `src/fixtures/health-view.json`
 * is a sample; a Rust test reads it too. A figure that is not known is `null`,
 * never 0; its unit is in its column's name (`_pm` per mille, `_us`, `_ms`,
 * `_bs` bytes a second, `_kib`, `_mib`, `_c` hundredths, none: a number).
 */

/** Where on the way a call loses time, in this order. */
export const PLACES = ["desk", "transport", "queues", "server", "window"] as const;
export type Place = (typeof PLACES)[number];
export type StationState = "ok" | "slow" | "bad" | "unknown";
/** The node, Deck's computer, and Deck's side of the way between them. */
export type Side = "node" | "desk" | "link";
/** How sure a finding is; `early`: only from the brief, the rest has not come. */
export type Sure = "likely" | "possible" | "early";
export type NetSide = "here" | "there" | "both" | "unknown";
/** Why a column is `null` for good; without one it had no base for a rate yet. */
export type Cap = "unsupported" | "denied" | "failed";
/** `old`: the server does not know `deck.health.*`; `away`: not reached, and nothing kept of it. */
export type Support = "yes" | "old" | "away";

export type Trouble = "cpu" | "memory" | "disk_slow" | "disk_full" | "queue" | "handler" | "net" | "ui" | "transport" | "link_lost";
/** The last three are no degradation: a run began, agents were started, a link came back. */
export type Kind = Trouble | "started" | "agents" | "reconnected";

/** One figure, and the limit it passed. */
export interface Fact { col: string; value: number; limit?: number }
export interface Shown extends Fact { side: Side }
export interface Station { place: Place; state: StationState; facts: Shown[] }

export interface Proc {
  /** The measuring process itself, the tree of an agent's host, or neither. */
  kind: "own" | "agent" | "other";
  /** `other`: the program's file name. */
  name?: string;
  /** `agent`: its pane and session. */
  pane?: string;
  session?: string;
  procs: number;
  /** Per mille of one core. */
  cpu_pm: number | null;
  /** Shared pages count in every process that has them. */
  rss_kib: number | null;
  rd_bs: number | null;
  wr_bs: number | null;
}
/** `cpu`, `rss`, `io`: which rows of `list` lead, in their order. */
export interface Top { at: number; span: number; list: Proc[]; cpu: number[]; rss: number[]; io: number[]; seen: number; hidden: number }

export interface Finding {
  kind: Kind;
  place: Place;
  side: Side;
  sure: Sure;
  /** `transport` and `net` only. */
  net?: NetSide;
  began: number;
  /** `null`: now. */
  ended: number | null;
  facts: Shown[];
  /** What would look the same. */
  or: Kind[];
  lead?: Proc;
}

/** Points are even: `from + i * step`; `null` is a gap. */
export interface Line { side: Side; col: string; mean: (number | null)[]; max: (number | null)[] }

export type Part = "slot" | "dial" | "send" | "serve" | "out" | "credit" | "rest" | "parse" | "whole" | "wait" | "run" | "write";
export type Group = "pulse" | "act" | "open" | "history" | "state" | "files" | "bots" | "tasks" | "accounts" | "archive" | "git" | "usage" | "health" | "other";
/** A part of the calls of a group in the whole period. */
export interface CallsShown {
  side: Side; group: Group; part: Part; n: number;
  mean_us: number | null;
  /** `null` for too few. */
  p95_us: number | null; p99_us: number | null;
  max_us: number; timeouts: number; cancelled: number; errors: number; unsplit: number;
}
export interface Queue { prio: number; n: number; bytes: number; oldest_ms: number; in_bs: number | null; out_bs: number | null }

export interface EventShown {
  side: Side; id: string; kind: Kind; began: number; peak: number;
  /** `null`: it goes on, or the run ended first. */
  ended: number | null;
  again: number; facts: Fact[]; before?: Top; at_peak?: Top;
}

/** How whole one side's data are. */
export interface Cover {
  side: Side;
  /** The newest figure's age; `null`: there is none. */
  age_ms: number | null;
  stale: boolean;
  every_ms: number | null;
  /** Times without data in the period, `[from, to]`. */
  gaps: [number, number][];
  loading: boolean;
  caps: Record<string, Cap>;
  /** `cores`, `mem_total_mib`, … */
  fixed: Record<string, number>;
}

export interface View {
  v: number;
  /** Deck's clock; the node's times are already put on it. */
  now: number;
  from: number; to: number; step: number;
  support: Support;
  connected: boolean;
  /** Of the brief only: the rest has not come. */
  early: boolean;
  detail_until: number | null;
  cover: Cover[];
  /** The five places in their order. */
  chain: Station[];
  findings: Finding[];
  lines: Line[];
  calls: CallsShown[];
  /** Deck's outboxes to that machine now, by priority. */
  queues: Queue[];
  events: EventShown[];
  top_node: Top | null;
  top_desk: Top | null;
}

/** What the window tells of itself every 5 s; `null` while it is hidden. */
export interface WindowReport { lagMs: number | null; paintMs: number | null; hidden: boolean }
