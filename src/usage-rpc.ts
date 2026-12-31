// The replies of `deck.usage.*` (server/crates/deck-usage/src/wire.rs says
// what each field means). `src/fixtures/usage-rpc.json` is a sample of each.

/** Where what stands in a cell; a reply brings it as `header`. */
export const USAGE_HEADER = [
  "in", "out", "cr", "cw", "calls", "ms", "est", "paid",
  "no_in", "no_out", "no_cr", "no_cw", "no_ms", "no_est", "no_paid",
  "more", "rest", "rest_ms", "rest_est",
] as const;
export type UsageField = (typeof USAGE_HEADER)[number];
/** `null`: there is something, and none of it is known. Money: millionths of a USD. */
export type UsageCell = (number | null)[];

export interface UsageGroup { key: string; name: string | null; cell: UsageCell }
export interface UsageSlice { rows: UsageGroup[]; other: { groups: number; cell: UsageCell } | null }
export type UsageSliceName =
  | "nodes" | "identities" | "providers" | "models" | "consumers" | "sources" | "stages" | "marks";

/** A part of the total; what no call accounts for has tokens and no calls. */
export interface UsageShare { calls: number; tokens: number }
/** Why a consumer, a task or a stage is unknown: the first link that is missing, each call once. */
export const USAGE_WHY = ["before", "unseen", "message", "chain", "agent", "service", "rest"] as const;
export type UsageWhy = (typeof USAGE_WHY)[number];
/** How much of the total has each of the three, and why the rest of it lacks one. */
export interface UsageAttribution { consumer: UsageShare; task: UsageShare; stage: UsageShare; unknown: Record<UsageWhy, UsageShare> }

export interface UsageCoverage {
  from: number | null;
  importing: boolean;
  behind: number;
  foreign: number;
  unlisted: { compact: number; requests: number };
  /** In the total. */
  rest: UsageCell | null;
  /** Beside the total, both. */
  history_gap: UsageCell | null;
  unsettled: UsageCell | null;
  no_total: number;
  undecided: number;
  incomplete: number;
  bad_lines: number;
  /** An older deck-server does not say. */
  attribution?: UsageAttribution;
}

export interface UsageReport {
  v: number;
  store_id: string;
  now: number;
  header: string[];
  coverage: UsageCoverage;
  total: UsageCell;
  overhead: { known: UsageCell; unknown: UsageCell };
  buckets: UsageCell[];
  groups: Record<UsageSliceName, UsageSlice>;
}

export type UsageBy = "task" | "session" | "agent" | "stage" | "mark";
export type UsageSort = "tokens" | "est" | "calls" | "ms";
/** All that is named has to fit; the values are the keys of the groups. */
export type UsageWhere = Partial<Record<
  | "identity" | "provider" | "model" | "consumer" | "source" | "stage" | "mark" | "task" | "session" | "agent",
  string
>>;

export interface UsageRow {
  key: string;
  title: string | null;
  project: string | null;
  first: number;
  last: number;
  cell: UsageCell;
}
export interface UsageDetail {
  v: number;
  store_id: string;
  now: number;
  header: string[];
  by: UsageBy;
  sort: UsageSort;
  rows: UsageRow[];
  next: string | null;
}

export interface UsageCall {
  id: string;
  rest: boolean;
  at: number;
  provider: string;
  model: string;
  plan: string | null;
  identity: string | null;
  session: string | null;
  agent: string | null;
  task: string | null;
  consumer: string | null;
  source: string | null;
  stage: string | null;
  mark: string | null;
  in: number | null;
  out: number | null;
  cr: number | null;
  cw: number | null;
  ms: number | null;
  est: number | null;
  paid: number | null;
  inc: string[];
}
export interface UsageCalls {
  v: number;
  store_id: string;
  now: number;
  rows: UsageCall[];
  next: string | null;
}

/** Why a bot ran: its time or a wake, an event or a task in its queue, the user's answer, deck-server's own work on it. */
export const USAGE_BOT_WHY = ["time", "event", "answer", "service"] as const;
/** How a run ended. `said`: the bot itself reports it did something, its run did not confirm it (`proofs`). */
export const USAGE_BOT_OUT = ["confirmed", "said", "nothing", "waits", "failed", "stopped", "refused", "running", "unknown"] as const;
export type UsageBotWhy = (typeof USAGE_BOT_WHY)[number];
export type UsageBotOut = (typeof USAGE_BOT_OUT)[number];
/** The runs of one cause and one outcome; `again`: they repeat work that failed or was cut. */
export interface UsageBotRow { why: UsageBotWhy | null; again: boolean; out: UsageBotOut; runs: number; /** Of them, those that asked the model. */ asked: number; cell: UsageCell }
/** What a bot's spend was for. The cells of `rows` and `untied` are the total. */
export interface UsageBot {
  v: number;
  store_id: string;
  now: number;
  header: string[];
  bot: string;
  name: string | null;
  total: UsageCell;
  /** Of calls no run is known for. */
  untied: UsageCell;
  rows: UsageBotRow[];
  /** Checks that asked no model and found nothing. */
  looks: number;
  /** Since when this node notes runs; `null`: it has noted none. */
  since: number | null;
  /** Confirmed results, each once. */
  results: number;
  /** Beside `results`: how many of those the bot's sessions spoke of its program found afterwards (`there`), looks for (`waiting`) or did not find, by
   *  reason; `none`: runs that spoke of one nobody looks for. Absent: the bot has no such program, or the server is from before that (#223). */
  proofs?: Record<string, number>;
}

/** One bot of `UsageBots`: what `UsageBot` has too is the same there. */
export interface UsageBotPart extends Pick<UsageBot, "bot" | "name" | "total" | "untied" | "rows" | "looks" | "results" | "proofs"> {
  /** Its first and last run or look the node knows of, whenever that was; `null`: of none. */
  first: number | null;
  last: number | null;
}
/** Every bot that ran, looked or cost anything in the period. */
export interface UsageBots {
  v: number;
  store_id: string;
  now: number;
  header: string[];
  since: number | null;
  bots: UsageBotPart[];
  /** So many that spent less did not fit into the reply. */
  more: number;
}

export interface UsageBotsAsk { from: number; to: number }
export interface UsageBotAsk { from: number; to: number; bot: string }
export interface UsageReportAsk { edges: number[] }
export interface UsageDetailAsk {
  from: number;
  to: number;
  where?: UsageWhere;
  by: UsageBy;
  sort?: UsageSort;
  cursor?: string;
  limit?: number;
}
export interface UsageCallsAsk { from: number; to: number; where?: UsageWhere; cursor?: string; limit?: number }
