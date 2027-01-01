import { wording } from "./lexicon/copy";

/**
 * CONSTRUCTS (#76, ADR 0013): the bots of every linked node, as their nodes tell it
 * (`deck.construct.*`). Deck keeps nothing of its own and decides nothing: it shows, asks,
 * and is the way between nodes that do not know each other (`relayed`, `moveConstruct`).
 */

export type Trigger = { kind: "interval"; every_s: number } | { kind: "cron"; cron: string; tz?: string } | { kind: "live" } | { kind: "event" };
/** One bot in a node's list (server: `engine::summary`). */
export interface Construct {
  id: string; name: string; about: string; owner: string; version: number; last_version: number; revision: number;
  trigger: Trigger;
  desired: "active" | "paused" | "stopped";
  state: "active" | "paused" | "stopped" | "failed";
  reason: string | null; waiting: string | null;
  /** Since when a run goes on; whether a live one is connected. */
  running: number | null; listening: boolean | null;
  next_ms: number | null; last_ok_ms: number | null; failures: number;
  last_run: { at_ms: number; ms: number; ok: boolean; reason: string | null; kind: string; events: number } | null;
  pending: number; attention: number;
  asks: { version: number; wants: string[] }[];
  ai_today: number; ai_total: number; ai_per_day: number;
  trial: string; tested: boolean; leaving: string | null; arriving: boolean;
  /** Set when it is no construct but a chat that wakes itself: the run to open, and until when it repeats. */
  chat?: { pane: string; asks: boolean; linked: boolean; ends_ms: number };
  /** From here on ADR 0016; an older server says none of it (`features` of its node tells). */
  life?: BotLife;
  /** What the bot does next, in its own words. */
  next?: string | null;
  /** Only a bot whose events are tasks. */
  queue?: { active: number; max: number; queued: number; held: number; waiting: number; /** When a worker of a task ended last: its tasks are worth asking for again. */ step_ms?: number };
  postmortem_ms?: number;
  /** While a comparison of it goes on: how many examples are through (#229). */
  comparing?: number;
}

// ---- the life of a bot (ADR 0016, "Settled after the second review") ----

/** A part of ADR 0016 a node does. Clients go by this alone: what is not named is not offered. */
export type Feature = "life" | "ledger" | "holds" | "queue" | "migration" | "postmortem" | "backup" | "diff" | "advice";
export interface Life { kind: "once" | "until" | "deadline" | "persistent"; source?: string; id?: string; condition?: string; deadline?: string; end: "stop" | "archive" | "dispose" }
/** What a source says about the end: `work.done`, or a session's `[done]`. */
export interface Evidence { id?: string; state: "done" | "open" | "cancelled" | "unknown"; version?: string; proof?: Record<string, unknown>; children_open?: number; undelivered?: number; error?: string }
export type Outcome = "succeeded" | "cancelled" | "expired" | "replaced";
export interface Ended { outcome: Outcome; at_ms: number; reason: string | null; proof: Record<string, unknown> | null; end: Life["end"] }
export interface BotLife { spec: Life; last_look: { at_ms: number; run: string; evidence: Evidence } | null; proof: Record<string, unknown> | null; ending: "confirmed" | "draining" | "recorded" | "released" | "ended" | null; ended?: Ended | null }
/** The run of a bot that made something. */
export interface RunOwner { bot: string; version: number; task: string | null; run: string }
/** What contract 2 adds to a spec. */
export interface Contract2 { goal?: string; accept?: string[]; effects?: string[]; life?: Life; queue?: { active: number; stall_s: number; task_max_s: number }; authors?: string[] }

/** `node`. `contract` is what every client may count on, `contracts` all it reads. */
export interface NodeSays { contract: number; contracts?: number[]; features?: string[]; os: string; tz: string; programs_allowed: boolean; isolation: string | null; reason: string | null; agent: boolean; agent_reason: string | null; programs: string[]; load?: NodeLoad; /** So that nodes see the same bot on another one: no text of it. Read by servers only. */ bots?: { id: string; created_ms: number; ended: boolean; digest: string; marks: string[] }[]; /** What the user said of the data allowed there. */ data?: string | null }
/** Shares of 1 (`cpu`: the load average a core); `unread`: what this system does not say. `over`: why no task starts. */
export interface NodeLoad { cpu: number | null; memory: number | null; io: number | null; over: string | null; unread: string[] }
/** What `list` says besides the bots. `migration`: null while the node has none. */
export interface ListSays { contract?: number; seq: number; now_ms: number; bots: Construct[]; broken: Broken[]; features?: string[]; /** The open ones of every bot. */ holds?: Hold[]; /** `false`: ICE is switched off, so no call is held. */ ice?: boolean; archived?: number; migration?: MigrationShort | null }

export type RecordKind = "run" | "task" | "fact" | "hypothesis" | "attempt" | "decision" | "result" | "next" | "hold" | "end" | "postmortem" | "migration" | "effect" | "review" | "role";
export interface LedgerRecord {
  seq: number; op?: string; at_ms: number; kind: RecordKind; bot?: string; bot_name?: string; bot_version?: number; task?: string; run?: string; worker?: string; parent?: string;
  thread?: string; artifact?: string; action?: string; text?: string; data?: unknown; cost?: Record<string, unknown>;
}
/** `ledger.search`, the newest first; the next page is asked for with `before`: the last `seq`. */
export interface LedgerSearch { query?: string; bot?: string; task?: string; kind?: RecordKind | RecordKind[]; run?: string; thread?: string; artifact?: string; action?: string; from_ms?: number; to_ms?: number; before?: number; after?: number; limit?: number }
export interface LedgerPage { records: LedgerRecord[]; more: boolean }
/** `ledger.bots`: every bot the ledger knows, also those that are gone. */
export interface LedgerBots { bots: { id: string; name: string; records: number; first_ms: number; last_ms: number; /** Not gone from this node. */ here: boolean }[] }
/** `postmortem`; with `look: true` it asks for none and only says how it stands. `error`: why the last try failed. */
export interface Postmortem { id: string; state: "queued" | "running" | "nothing_new" | "none"; new_records: number; error: string | null; postmortem: LedgerRecord | null }

/** A copy of all bots and the ledger; `bots` and `archived` by id, with their names. */
export interface BackupCopy { name: string; why: string; at_ms: number; version: string; node: string; bytes: number; files: number; bots: { id: string; name: string }[]; archived: { id: string; name: string }[]; left_out: string[] }
/** `ledger.verify`: a copy brought back into a scratch folder and compared. `only_in_copy`: records that are gone here. */
export interface Verified { ok: boolean; name: string; at_ms: number; files: number; bytes: number; bots: number; records: number; only_in_copy: number | null; left_out: string[]; problems: string[] }
/** `backup.list`, the newest first. `error`: why there is no new one. */
export interface BackupList { dir: string; copies: BackupCopy[]; unreadable: string[]; registry: string; error: string | null; verified: Verified | null; ledger_bytes: number }
/** `backup.restore`; without `confirm` what it would do. `stay`: what does not come back, and why. */
export interface Restored { name: string; at_ms: number; restored: boolean; bots: { id: string; name: string }[]; stay: { id: string; name: string; why: string }[]; ledger: string; left_out: string[] }

/** `open` waits for the user; `later`: they put it off. The rest is over. */
export type HoldState = "open" | "later" | "allowed" | "spent" | "maybe_ran" | "declined" | "replied" | "withdrawn" | "stale";
export interface Hold {
  /** `H-<n>`: only the bot's own; the same on another bot is another one. */
  id: string; bot: string; bot_version: number; revision: number; task: string | null; run: string; who: string | null;
  /** `call`: ICE asks about it; `question`: the bot does; `limit`: a task goes on for too long. The last two have `call.question`. */
  kind: "call" | "question" | "limit";
  tool: string; call: Record<string, unknown>; cwd: string | null; digest: string; rule: string;
  /** The rule's words; `advice` and `consequence` are the agent's own. */
  risk: string; advice: string | null; consequence: string | null; thread: string | null; due: number | null; at_ms: number;
  state: HoldState; seq: number;
  /** The same call was held before, as that one. The user's words, and until when they put it off. */
  before: string | null; text: string | null; until_ms: number | null;
}
/** `hold.answer`. `id`: the bot. The answer holds only for this `seq` and this version of the bot. */
export interface HoldAnswer { id: string; hold: string; seq: number; version: number; answer: "allow_once" | "decline" | "reply" | "later"; text?: string; until_ms?: number }

export type TaskState = "queued" | "starting" | "running" | "held" | "waiting" | "paused" | "interrupted" | "done" | "failed" | "cancelled";
export interface BotTask {
  key: string; title: string; state: TaskState; priority: number; deadline_ms: number | null; after: string[]; resource: string | null; claim: string | null;
  holds: string[]; /** For the user (`held`), or for something outside or another task (`waiting`). */ wait: { what: string | null; until_ms: number | null } | null;
  /** The ways that led nowhere. */ attempts: { way: string; conditions: string; run: string; at_ms: number; seen: string }[];
  started_ms: number | null; progress_ms: number | null; /** The last worker of it that ended. */ step?: { at_ms: number; text: string } | null; sessions: number; result: string | null; error: string | null;
}
export interface TaskSet { id: string; key: string; action: "pause" | "resume" | "cancel" | "priority"; value?: number }

export interface Archived { id: string; name: string; at_ms: number; outcome: Outcome; proof: Record<string, unknown> | null; reason?: string | null }
export interface ArchivePage { bots: Archived[]; more: boolean }

export type MigrationState = "" | "backup" | "inventory" | "sort" | "prepare" | "try" | "switch" | "report";
/** `version`: done up to there; `of`: what this build brings; `done` of `total` bots. */
export interface MigrationShort { version: number; of: number; state: MigrationState; done: number; total: number }
export type MigrationClass = "active" | "waiting" | "finished" | "permanent" | "duplicate" | "overlap" | "unclear";
export interface MigrationSide { contract: number; version: number; life: Life | null; trigger: Trigger; desired: string }
export interface MigratedBot { id: string; name: string; class: MigrationClass; step: string; reason: string | null; evidence: unknown; before: MigrationSide | null; after: MigrationSide | null; open: unknown; undo: boolean }
export interface Migration { version: number; of: number; state: MigrationState; bots: MigratedBot[]; /** Chats and schedules: never changed, only told. */ others: { kind: string; name: string; advice: string }[]; unreadable: { what: string; why: string }[] }

/** A chat that wakes itself (`/loop`), as its node tells it (server: `deck_agent::loops`). */
export interface ChatBot { pane_id: string; session_id: string; status: "idle" | "working" | "blocked"; connected: boolean; failed: boolean; last_ms: number | null; jobs: { id: string; cron: string; prompt: string; created_ms: number; ends_ms: number }[] }
export interface ConstructEvent { key: string; target: string | null; at_ms: number; stage: "new" | "ready" | "acting" | "unknown" | "failed"; attempts: number; error: string | null; due_ms: number | null; yours: boolean }
/** What sets it to work, and how often a day the model is asked though nothing changed (#222). Its node computes it from the spec. */
export interface Wakes { by: "check" | "live" | "event" | "time"; idle_calls_per_day: number; why: string }
/** Two looks of a trial, one right after the other: `n` things would be work again. */
export interface Idle { compared: boolean; n: number; keys: string[]; why: string }
export interface Trial { version?: number; state: string; reason?: string | null; /** Not of an older server. */ wakes?: Wakes; /** Only of a version whose program looks at its source. */ idle?: Idle }
/** With how much it works once there is work (#227). */
export interface Mode { is: "program" | "ask" | "limited" | "whole"; why: string; needs?: string[] }
/** A harness of its own (#226): what was asked for, and what its last start said it has. */
export interface Harness { asked: { tools?: string[] | null; needs?: string[]; instructions?: string[] }; got: Record<string, unknown> | null; own: string[]; unverified: string[]; changed: string[] }
export interface ConstructDetails extends Omit<Construct, "trial"> {
  trial: Trial;
  wakes?: Wakes;
  /** Not of an older server; `harness`: `null` for a bot without one. */
  mode?: Mode; harness?: Harness | null;
  /** Its runs now; who made it, when that was a bot. */
  runs?: { run: string; task: string | null; since_ms: number }[];
  parent?: RunOwner | null;
  spec: Contract2 & { permissions: { network: boolean; read: string[]; actions: { kind: string; target: string }[] }; secrets: { env: string; from: string; for: string[] }[]; limits: { timeout_s: number; processes: number; memory_mb: number; output_kb: number; ai_per_day: number }; work: { agent?: { workspace?: string; harness?: Harness["asked"] | null } } & Record<string, unknown> };
  versions: { version: number; tested: boolean; asks: string[] | null; runs: boolean }[];
  events: ConstructEvent[];
}
/** `diff`: from one version of a bot to another. `lines`: a unified diff; `null`: the field is not there. */
export interface VersionDiff { from: number; version: number; files: { path: string; change: "added" | "removed" | "changed"; lines: string[] }[]; spec: { field: string; from: unknown; to: unknown }[] }
export interface ConstructRun { n: number; run?: string; task?: string; at_ms: number; ms: number; kind: string; ok: boolean; reason?: string; events: number; ai: number; log?: string; notes?: string[]; times: number; version: number; /** What claude said it cost: `ai`, `in`, `out`, `usd` (list price), ... */ cost?: Record<string, unknown> }

/** A record of a bot that its node could not load: it has no card. */
export interface Broken { id: string; reason: string }
/** What Deck knows of one node. `at`: when it last answered; `error`: why it does not now. */
export interface ConstructNode { id: string; name: string; at: number | null; error: string | null; old: boolean; bots: Construct[]; broken: Broken[]; /** Its clock minus this computer's. */ skew: number;
  /** The parts of ADR 0016 it does; none on an older server. */ features: string[]; holds: Hold[]; archived: number; migration: MigrationShort | null; /** `false`: ICE is off there, so nothing is held. */ ice: boolean }
/** Pure. May this be offered on that node? An older server knows nothing of it. */
export const does = (n: Pick<ConstructNode, "features" | "old">, f: Feature) => !n.old && n.features.includes(f);
/** A bot on its card. `id` is node and bot: ids repeat on two nodes while one is moved, and a list keeps its rows by it (#106). */
export interface Placed { id: string; bot: Construct; node: ConstructNode }
export const placeId = (node: string, bot: string) => `${node}|${bot}`;

export type Group = "active" | "paused" | "failed" | "unknown" | "stopped";
/** As the panel shows them: what failed stands first, so it is seen without scrolling. */
export const GROUPS: readonly Group[] = ["failed", "active", "paused", "unknown", "stopped"];

/** Pure. A node that does not answer says nothing about now: neither ACTIVE nor FAILED. */
export const groupOf = (x: Placed): Group => (x.node.error !== null ? "unknown" : x.bot.state);

/** Pure. Every bot of every node once; by name, then node. */
export function placed(nodes: ConstructNode[]): Placed[] {
  const all = nodes.flatMap((node) => node.bots.map((bot) => ({ id: placeId(node.id, bot.id), bot, node })));
  return all.sort((a, b) => a.bot.name.localeCompare(b.bot.name) || a.node.name.localeCompare(b.node.name) || a.bot.id.localeCompare(b.bot.id));
}
/** Pure. The same in their groups. */
export const grouped = (nodes: ConstructNode[]): { id: Group; items: Placed[] }[] => {
  const all = placed(nodes);
  return GROUPS.map((id) => ({ id, items: all.filter((x) => groupOf(x) === id) })).filter((g) => g.items.length);
};

// ---- what a command is meant for ----

/** A bot as it was when the user opened its menu or box: plain values, so nothing that happens later turns them into another bot. */
export interface Aim { id: string; node: string; bot: string; name: string; version: number; trigger: string }
export const aimAt = (x: Placed): Aim => ({ id: x.id, node: x.node.id, bot: x.bot.id, name: x.bot.name, version: x.bot.version, trigger: JSON.stringify(x.bot.trigger) });
/**
 * Pure. Why the command must not go out: what the user saw is not what is there now. Its revision is no such sign, every
 * event raises it. `period`: the command writes a new one, so the old one counts too.
 */
export function strayed(aim: Aim, now: Placed | undefined, period = false): "gone" | "lost" | "changed" | null {
  if (!now) return "gone";
  if (now.node.error !== null) return "lost";
  return now.bot.version !== aim.version || (period && JSON.stringify(now.bot.trigger) !== aim.trigger) ? "changed" : null;
}

/** Pure. The nodes with records they could not load. `stale`: said before the contact was lost. */
export const brokenOf = (nodes: ConstructNode[]) => nodes.filter((n) => n.broken.length).map((n) => ({ id: n.id, name: n.name, stale: n.error !== null, records: n.broken }));

/** Pure. `*\/5 * * * *` is every 5 minutes; a line that is no plain period stays as it is. */
export function triggerOf(cron: string): Trigger {
  const f = cron.trim().split(/\s+/);
  const step = (x: string, of: number) => { const n = x === "*" ? 1 : Number(/^\*\/(\d+)$/.exec(x)?.[1] ?? 0); return n > 0 && of % n === 0 ? n : null; };
  if (f.length === 5 && f.slice(2).every((x) => x === "*")) {
    const min = f[1] === "*" ? step(f[0], 60) : null;
    if (min) return { kind: "interval", every_s: min * 60 };
    const hours = /^\d+$/.test(f[0]) ? step(f[1], 24) : null;
    if (hours) return { kind: "interval", every_s: hours * 3600 };
  }
  return { kind: "cron", cron };
}

/** Pure. A chat that wakes itself as a card among the bots. `pane`: its id in Deck; `name`: its tab's. */
export function chatBot(c: ChatBot, pane: string, name: string): Construct {
  const first = c.jobs[0];
  return {
    id: `chat:${c.pane_id}`, name, about: c.jobs.map((j) => j.prompt).join("\n"), owner: "", version: 1, last_version: 1, revision: 1, trigger: triggerOf(first.cron),
    desired: "active", state: c.failed ? "failed" : "active", reason: null, waiting: null, running: c.status === "working" ? c.last_ms ?? first.created_ms : null, listening: null, next_ms: null, last_ok_ms: null, failures: 0,
    last_run: c.last_ms === null ? null : { at_ms: c.last_ms, ms: 0, ok: true, reason: null, kind: "check", events: 0 },
    pending: 0, attention: 0, asks: [], ai_today: 0, ai_total: 0, ai_per_day: 0, trial: "ok", tested: true, leaving: null, arriving: false,
    chat: { pane, asks: c.status === "blocked", linked: c.connected, ends_ms: Math.max(...c.jobs.map((j) => j.ends_ms)) },
  };
}

/** Pure. `12s`, `5 min`, `3 h`, `2 d`. */
export function span(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)} min`;
  if (s < 86400) return `${Math.floor(s / 3600)} h`;
  return `${Math.floor(s / 86400)} d`;
}

/** Pure. A period in its largest whole unit: 90 → `90 s`, 300 → `5 min`. */
const every = (s: number) => (s % 86400 === 0 ? `${s / 86400} d` : s % 3600 === 0 ? `${s / 3600} h` : s % 60 === 0 ? `${s / 60} min` : `${s} s`);

/** Pure. When it runs, in words. */
export function periodOf(t: Trigger): string {
  if (t.kind === "interval") return wording.constructs.every(every(t.every_s));
  if (t.kind === "cron") return `${t.cron}${t.tz ? ` · ${t.tz}` : ""}`;
  return t.kind === "live" ? wording.constructs.live : wording.constructs.onEvent;
}

/** Pure. What the user typed as a period: `30s`, `5 min`, `2h`, `1d`, or a cron line (with its zone after it). */
export function parsePeriod(text: string): Trigger | null {
  const t = text.trim();
  const m = /^(?:every\s+)?(\d+)\s*(s|sec|m|min|h|d)$/i.exec(t);
  if (m) {
    const unit = { s: 1, m: 60, h: 3600, d: 86400 }[m[2][0].toLowerCase()]!;
    const every_s = Number(m[1]) * unit;
    return every_s >= 10 ? { kind: "interval", every_s } : null;
  }
  const f = t.split(/\s+/);
  const zone = f.length === 6 && /^[A-Za-z_]+(\/[\w+-]+)*$/.test(f[5]) ? f[5] : undefined;
  if ((f.length === 5 || zone) && f.slice(0, 5).every((x) => /^[\d*,/A-Za-z-]+$/.test(x))) return { kind: "cron", cron: f.slice(0, 5).join(" "), ...(zone ? { tz: zone } : {}) };
  return null;
}

/** Pure. What of it waits for the user's word now. */
export const holdsOf = (x: Placed) => x.node.holds.filter((h) => h.bot === x.bot.id && h.state === "open");

/** Pure. Its events that only a person can settle. `attention` counts the holds too, for a Deck that does not know them. */
export const unsettledOf = (x: Placed) => Math.max(0, x.bot.attention - x.node.holds.filter((h) => h.bot === x.bot.id).length);
/** Pure. Does it wait for the user, with whatever it is. */
export const needsUser = (x: Placed) => holdsOf(x).length > 0 || unsettledOf(x) > 0 || x.bot.asks.length > 0 || !!x.bot.chat?.asks;

/** Pure. When its life ends, in words; `null`: it has no end, or its node does not say. */
export function lifeOf(l: Life | undefined): string | null {
  const w = wording.constructs;
  if (!l || l.kind === "persistent") return null;
  if (l.kind === "once") return w.lifeOnce;
  const by = l.deadline ? w.lifeBy(dateOf(l.deadline)) : null;
  return l.kind === "until" ? [w.lifeUntil(l.condition ?? l.id ?? ""), by].filter(Boolean).join(" · ") : by;
}
/** Pure. An ISO time as this computer writes it; what is none stays as it is. */
export function dateOf(t: string | number): string {
  const d = new Date(t);
  return Number.isNaN(d.getTime()) ? String(t) : d.toLocaleString([], { dateStyle: "medium", timeStyle: "short" });
}

/** Pure. Why it runs and what a quiet day costs, in words; `trial`: what its last good trial saw of that. `null`: its node does not say. */
export function wakesOf(d: Pick<ConstructDetails, "wakes" | "trial" | "version" | "spec">): { why: string; calls: string; trial: string | null } | null {
  const w = wording.wakes;
  if (!d.wakes) return null;
  const { version, state, wakes, idle } = d.trial;
  const other = version !== undefined && version !== d.version;
  const looks = !idle ? null : !idle.compared ? w.notCompared(idle.why) : idle.n ? w.again(idle.n, idle.keys.join(", ")) : w.same;
  // Of a version that does not run yet, its own number counts.
  const parts = state !== "ok" ? [] : other ? [w.version(version!), wakes && w.calls(wakes.idle_calls_per_day), looks] : [looks];
  // Its trial found work where nothing was to be new: then what the spec promises is not certain.
  const unsure = !other && state === "ok" && !!idle?.n && !!d.spec.work.agent;
  return { why: d.wakes.why, calls: unsure ? w.unsure : w.calls(d.wakes.idle_calls_per_day), trial: (looks || (other && wakes)) && parts.length ? parts.filter(Boolean).join(" · ") : null };
}

/** Pure. The slots of a queue and who sits in none: `2 of 3 busy · 4 queued`. */
export function slotsOf(q: NonNullable<Construct["queue"]>): string {
  const w = wording.constructs;
  return [w.slots(q.active, q.max), q.queued && w.queued(q.queued), q.held && w.heldTasks(q.held), q.waiting && w.waitingTasks(q.waiting)].filter(Boolean).join(" · ");
}

/** Pure. A failed one is not over: it can be tried again. */
export const taskOver = (t: BotTask) => t.state === "done" || t.state === "cancelled";
const TASK_ORDER: readonly TaskState[] = ["held", "running", "starting", "interrupted", "queued", "waiting", "paused", "failed"];
/** Pure. The open tasks, those that need the user first; what is over stands apart, the newest first. */
export function tasksSorted(all: BotTask[]): { open: BotTask[]; over: BotTask[] } {
  const rank = (t: BotTask) => { const i = TASK_ORDER.indexOf(t.state); return i < 0 ? TASK_ORDER.length : i; };
  const over = (t: BotTask) => taskOver(t);
  return {
    open: all.filter((t) => !over(t)).sort((a, b) => rank(a) - rank(b) || b.priority - a.priority || (a.deadline_ms ?? Infinity) - (b.deadline_ms ?? Infinity) || a.key.localeCompare(b.key)),
    over: all.filter(over).sort((a, b) => (b.progress_ms ?? b.started_ms ?? 0) - (a.progress_ms ?? a.started_ms ?? 0)),
  };
}

/** Pure. The server's sentence, without what Deck and the wire put before it. */
export const plain = (e: unknown) => String(e).replace(/^Error: /, "").replace(/^the server refused [\w.]+: /, "").replace(/^[a-z_]+: /, "");

/** Pure. What a source or an agent gave as proof, evidence or a list of open things: any JSON, as lines of plain text. */
export function linesOf(v: unknown): string[] {
  if (v === null || v === undefined || v === "" || v === false) return [];
  if (Array.isArray(v)) return v.flatMap(linesOf);
  if (typeof v === "object") return Object.entries(v).flatMap(([k, x]) => { const l = linesOf(x); return l.length ? [`${k}: ${l.join(", ")}`] : []; });
  return [String(v)];
}

/** Pure. The exact call, as it would run: a command as it is, the rest of its fields under it; other tools field by field. */
export function callText(h: Pick<Hold, "tool" | "call">): string {
  const { command, ...rest } = h.call ?? {};
  const fields = Object.entries(rest).map(([k, v]) => `${k}: ${typeof v === "string" ? v : JSON.stringify(v)}`);
  return [typeof command === "string" ? command : null, ...fields].filter((x) => x !== null).join("\n") || h.tool;
}

/** Pure. A card's second line: what happened last and when, or why nothing does. `now`: this computer's clock. */
export function lastOf(x: Placed, now: number): string {
  const w = wording.constructs;
  const { bot: b, node } = x;
  const ago = (ms: number) => span(now + node.skew - ms);
  if (node.error !== null) return node.at === null ? w.neverSeen : w.lastContact(span(now - node.at));
  if (b.leaving) return w.leaving(b.leaving);
  if (b.arriving) return w.arriving;
  if (b.chat?.asks) return w.chatAsks;
  if (b.chat && !b.chat.linked) return w.chatAway;
  if (b.life?.ended) return w.endedAs(w.outcomes[b.life.ended.outcome] ?? b.life.ended.outcome, ago(b.life.ended.at_ms));
  if (b.life?.ending) return w.ending;
  if (b.state === "failed") return b.reason ?? w.failed;
  if (b.trial === "running") return w.onTrial;
  if (b.asks.length) return w.asksFor(b.asks[0].wants.join(", "));
  const held = holdsOf(x).length;
  if (held) return w.held(held);
  if (unsettledOf(x)) return w.unsettled(unsettledOf(x));
  if (b.state === "active" && b.waiting) return b.waiting;
  if (b.running !== null) return w.runningNow;
  if (b.state === "active" && b.trigger.kind === "live") return b.listening ? w.listening : w.connecting;
  if (!b.last_run) return b.last_ok_ms !== null ? w.lastRun(ago(b.last_ok_ms)) : b.tested ? w.notYet : w.untested;
  return b.last_run.ok ? w.lastRun(ago(b.last_run.at_ms)) : w.lastFailed(ago(b.last_run.at_ms), b.last_run.reason ?? "");
}

export type Act = "pause" | "start" | "retry" | "details" | "open";
/** Pure. The one button of a card. An unknown write is never simply tried again: its card leads to the question. */
export function mainAct(x: Placed): Act | null {
  if (x.node.error !== null || x.bot.leaving || x.bot.arriving) return null;
  if (x.bot.chat) return "open";
  // An ended one starts only by way of `restore`.
  if (x.bot.life?.ended || x.bot.life?.ending) return "details";
  if (x.bot.asks.length || unsettledOf(x) || holdsOf(x).length) return "details";
  if (x.bot.state === "failed") return "retry";
  if (x.bot.state === "active") return "pause";
  return x.bot.tested ? "start" : "details";
}

// ---- Deck between the nodes ----

/** One `deck.construct.<method>` on a node; throws the server's sentence. */
export type Call = (node: string, method: string, params: Record<string, unknown>) => Promise<any>;
export interface RelayJob { id: number; node: string; method: string; params: Record<string, unknown> }

/** Pure. The node an agent named: by its name or id, whatever the case; "" is the agent's own. */
export function nodeNamed(nodes: { id: string; name: string }[], name: string, own: string): string {
  if (!name) return own;
  const same = (s: string) => s.trim().toLowerCase() === name.trim().toLowerCase();
  const hit = nodes.filter((n) => same(n.name) || same(n.id));
  if (hit.length === 1) return hit[0].id;
  throw new Error(`${hit.length ? "more than one node is" : "no node is"} called ${name}; Deck knows: ${nodes.map((n) => (hit.length ? `${n.name} (${n.id})` : n.name)).join(", ")}`);
}

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const message = (e: unknown) => String(e instanceof Error ? e.message : e).replace(/^Error: /, "");

/** Waits until `ok`; `false` after `ms`. */
async function until(ok: () => Promise<boolean>, ms: number, pause: number): Promise<boolean> {
  for (let left = ms; ; left -= pause) {
    if (await ok()) return true;
    if (left <= 0) return false;
    await sleep(pause);
  }
}

/**
 * Carries a bot from one node to another (server: `move_to.rs`). At every step at most one
 * copy may run. Broken off anywhere, the same call goes on: each step can be asked twice.
 * Until the old copy is gone a failure undoes the move; after that only the last step is left.
 */
export async function moveConstruct(call: Call, id: string, from: string, to: string, toName: string, pause = 700): Promise<void> {
  const here = await call(from, "get", { id }).catch((e) => { if (/there is no bot|not_found/.test(message(e))) return null; throw e; });
  if (!here) {
    // It left already; the new node only has to be told.
    const there = await call(to, "get", { id });
    if (!there.arriving) throw new Error(`the bot is on ${toName} already`);
    await call(to, "settle", { id });
    return;
  }
  const undo = async (why: unknown): Promise<never> => {
    // The new copy goes first: `stay` must not leave two that may run.
    await call(to, "refuse", { id });
    await call(from, "stay", { id });
    throw why;
  };
  try {
    const pack = await call(from, "files", { id });
    let there = await call(to, "receive", { id, spec: pack.spec, files: pack.files, created_ms: here.created_ms });
    if (!there.tested) {
      await call(to, "trial", { id });
      await until(async () => (there = await call(to, "get", { id })).trial?.state !== "running", 900_000, pause);
      if (there.trial?.state !== "ok") throw new Error(`it did not pass its trial on ${toName}: ${there.trial?.reason ?? "no answer"}`);
    }
    // What the bot has and that node does not do would be lost there: the old one refuses then.
    const features: string[] = (await call(to, "node", {})).features ?? [];
    if (!(await until(async () => (await call(from, "leave", { id, to: toName, features })).stopped === true, 180_000, pause))) throw new Error("the old one did not stop in time");
    const state = await call(from, "handover", { id });
    await call(to, "accept", { ...state, id });
  } catch (e) { await undo(e); }
  // From here on it is not undone: whether the old copy is gone may be unknown.
  await call(from, "gone", { id });
  await call(to, "settle", { id });
}

/** What only the user may do: no agent gets it through Deck, whatever its node lets by. */
const USERS_OWN = /^(approve|hold\.answer|migration\.undo)$/;
/** Anybody may ask for a plan or read the advice; to start the one and to refuse the other is the user's (#229). */
const usersOwn = ({ method, params }: RelayJob) => USERS_OWN.test(method) || (method === "compare" && params.confirm != null) || (method === "advise" && params.declined != null);

/**
 * Does what an agent of node `source` asked of another one. `move`: asks the user first (an
 * agent's word does not carry a bot with its rights to another machine).
 */
export async function relayed(p: { call: Call; source: string; deck: string; job: RelayJob; nodes: { id: string; name: string }[]; move: (id: string, from: string, to: string) => Promise<unknown> }): Promise<void> {
  const { job, source } = p;
  if (!(await p.call(source, "relay.take", { relay_id: job.id, deck: p.deck })).taken) return;
  const answer: Record<string, unknown> = { relay_id: job.id };
  try {
    if (usersOwn(job)) throw new Error("only the user can do this, in Deck");
    const node = nodeNamed(p.nodes, job.node, source);
    if (job.method === "move") answer.result = await p.move(String(job.params.id), node, nodeNamed(p.nodes, String(job.params.to ?? ""), source));
    else answer.result = await p.call(node, job.method, { ...job.params, ...(job.method === "create" ? { foreign: node !== source, made_by: null } : {}) });
  } catch (e) { answer.error = { code: "failed", message: message(e) }; }
  await p.call(source, "relay.answer", answer);
}

/**
 * Pure. What the button and a free request in a MAIN chat both start (#71, #119). It adds no rule of its own: the one
 * text that decides (one look or a bot, how long it lives, where, a new one or more of an old one) is `construct help`.
 */
/** A wish that was sent and not confirmed: nobody knows whether that MAIN has it. */
export interface Doubt { pane: string; name: string; text: string }
/** Pure. The doubt, while the words in the box are still those: others are another wish. */
export const doubtOf = (d: Doubt | null, text: string): Doubt | null => (d && d.text === text.trim() ? d : null);
/** Pure. As it was kept. */
export function parseDoubt(json: string | null): Doubt | null {
  try {
    const d = JSON.parse(json ?? "null") as Partial<Doubt> | null;
    return typeof d?.pane === "string" && typeof d.name === "string" && typeof d.text === "string" ? { pane: d.pane, name: d.name, text: d.text } : null;
  } catch { return null; }
}

export const newConstructText = (wish: string) =>
  `${wish.trim()}\n\n(From the window of the bots. Hand it to one worker, the wish word for word; it begins with \`deck-server construct help\` and decides by that alone.)`;

/** Pure. The bot a link in a chat leads to (`#construct/ID`, docs/constructs.md), else `null`. */
export const linkedBot = (href: string): string | null => /^#construct\/([\w.-]+)$/.exec(href)?.[1] ?? null;
/** Pure. Its card: on the node of that chat, else wherever it is now (a bot keeps its id when it moves). */
export const cardOf = (bot: string, all: Placed[], node: string | null): Placed | undefined => {
  const its = all.filter((x) => x.bot.id === bot && !x.bot.chat);
  return its.find((x) => x.node.id === node) ?? its.find((x) => !x.bot.leaving) ?? its[0];
};
