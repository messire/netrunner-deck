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
  /** Calls and questions of it that wait for the user. */
  holds?: number;
  /** Only a bot whose events are tasks. */
  queue?: { active: number; max: number; queued: number; held: number; waiting: number };
  postmortem_ms?: number;
}

// ---- the life of a bot (ADR 0016, "Shapes"): src/fixtures/constructs-rpc.json has one of each ----

export type Feature = "life" | "ledger" | "holds" | "queue" | "migration" | "postmortem" | "backup";
export interface Life { kind: "once" | "until" | "deadline" | "persistent"; source?: string; id?: string; condition?: string; deadline?: string; end: "stop" | "archive" | "dispose" }
/** What a source says about the end: `work.done`, or a session's `[done]`. */
export interface Evidence { id?: string; state: "done" | "open" | "cancelled" | "unknown"; version?: string; proof?: Record<string, unknown>; children_open?: number; undelivered?: number; error?: string }
/** How a life ended. `end`: "stop" stays in the list, the others are in the archive only. */
export interface Ended { outcome: "succeeded" | "cancelled" | "expired" | "replaced"; at_ms: number; reason: string; proof: unknown; end: Life["end"] }
export interface BotLife { spec: Life; last_look: { at_ms: number; run: string; evidence: Evidence } | null; proof: Record<string, unknown> | null; ending: "confirmed" | "draining" | "recorded" | "released" | "ended" | null; /** Once `ending` is "ended". */ ended: Ended | null }
/** The run of a bot that made something. */
export interface RunOwner { bot: string; version: number; task: string | null; run: string }
/** What contract 2 adds to a spec. */
export interface Contract2 { goal?: string; accept?: string[]; effects?: string[]; life?: Life; queue?: { active: number; stall_s: number; task_max_s: number }; authors?: string[] }

/** `node`. `contract` is what every client may count on, `contracts` all it reads. */
export interface NodeSays { contract: number; contracts?: number[]; features?: string[]; os: string; tz: string; programs_allowed: boolean; isolation: string | null; reason: string | null; agent: boolean; agent_reason: string | null; programs: string[]; load?: NodeLoad }
/** Shares of 1 (`cpu`: the load average a core); `unread`: what this system does not say. `over`: why no task starts. */
export interface NodeLoad { cpu: number | null; memory: number | null; io: number | null; over: string | null; unread: string[] }
/** What `list` says besides the bots. `migration`: null while the node has none. */
export interface ListSays { contract?: number; seq: number; now_ms: number; bots: Construct[]; broken: Broken[]; features?: string[]; /** The open ones of every bot. */ holds?: Hold[]; /** `false`: ICE is switched off, so no call is held. */ ice?: boolean; archived?: number; migration?: MigrationShort | null }

export type RecordKind = "run" | "task" | "fact" | "hypothesis" | "attempt" | "decision" | "result" | "next" | "hold" | "end" | "postmortem" | "migration";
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

export interface BotTask {
  key: string; title: string; state: "queued" | "starting" | "running" | "held" | "waiting" | "paused" | "interrupted" | "done" | "failed" | "cancelled";
  priority: number; deadline_ms: number | null; after: string[]; resource: string | null; claim: string | null; holds: string[];
  /** For the user (`held`), or for something outside or another task (`waiting`). */
  wait: { what: string | null; until_ms: number | null } | null;
  /** The ways that led nowhere. */
  attempts: { way: string; conditions: string; run: string; at_ms: number; seen: string }[];
  started_ms: number | null; progress_ms: number | null; sessions: number; result: string | null; error: string | null;
}
export interface TaskSet { id: string; key: string; action: "pause" | "resume" | "cancel" | "priority"; value?: number }

/** Every bot that ended, the newest first; the next page is asked for with `before`: the last `at_ms`. */
export interface ArchivePage { bots: ({ id: string; name: string } & Ended)[]; more: boolean }

export type MigrationState = "" | "backup" | "inventory" | "sort" | "prepare" | "try" | "switch" | "report";
/** `version`: done up to there; `of`: what this build brings. */
export interface MigrationShort { version: number; of: number; state: MigrationState; bots: number }
export interface Migration { version: number; of: number; state: MigrationState; bots: Record<string, unknown> }

/** A chat that wakes itself (`/loop`), as its node tells it (server: `deck_agent::loops`). */
export interface ChatBot { pane_id: string; session_id: string; status: "idle" | "working" | "blocked"; connected: boolean; failed: boolean; last_ms: number | null; jobs: { id: string; cron: string; prompt: string; created_ms: number; ends_ms: number }[] }
export interface ConstructEvent { key: string; target: string | null; at_ms: number; stage: "new" | "ready" | "acting" | "unknown" | "failed"; attempts: number; error: string | null; due_ms: number | null; yours: boolean }
export interface ConstructDetails extends Construct {
  /** Its runs now; who made it, when that was a bot. */
  runs?: { run: string; task: string | null; since_ms: number }[];
  parent?: RunOwner | null;
  spec: Contract2 & { permissions: { network: boolean; read: string[]; actions: { kind: string; target: string }[] }; secrets: { env: string; from: string; for: string[] }[]; limits: { timeout_s: number; processes: number; memory_mb: number; output_kb: number; ai_per_day: number }; work: { agent?: { workspace?: string } } & Record<string, unknown> };
  versions: { version: number; tested: boolean; asks: string[] | null; runs: boolean }[];
  events: ConstructEvent[];
}
export interface ConstructRun { n: number; run?: string; task?: string; at_ms: number; ms: number; kind: string; ok: boolean; reason?: string; events: number; ai: number; log?: string; notes?: string[]; times: number; version: number; /** What claude said it cost: `ai`, `in`, `out`, `usd` (list price), ... */ cost?: Record<string, unknown> }

/** A record of a bot that its node could not load: it has no card. */
export interface Broken { id: string; reason: string }
/** What Deck knows of one node. `at`: when it last answered; `error`: why it does not now. */
export interface ConstructNode { id: string; name: string; at: number | null; error: string | null; old: boolean; bots: Construct[]; broken: Broken[]; /** Its clock minus this computer's. */ skew: number }
/** A bot on its card: ids repeat on two nodes while one is moved. */
export interface Placed { key: string; bot: Construct; node: ConstructNode }

export type Group = "active" | "paused" | "failed" | "unknown" | "stopped";
export const GROUPS: readonly Group[] = ["active", "paused", "failed", "unknown", "stopped"];

/** Pure. A node that does not answer says nothing about now: neither ACTIVE nor FAILED. */
export const groupOf = (x: Placed): Group => (x.node.error !== null ? "unknown" : x.bot.state);

/** Pure. Every bot once, in its group; by name, then node. */
export function grouped(nodes: ConstructNode[]): { id: Group; items: Placed[] }[] {
  const all = nodes.flatMap((node) => node.bots.map((bot) => ({ key: `${node.id}|${bot.id}`, bot, node })));
  all.sort((a, b) => a.bot.name.localeCompare(b.bot.name) || a.node.name.localeCompare(b.node.name) || a.bot.id.localeCompare(b.bot.id));
  return GROUPS.map((id) => ({ id, items: all.filter((x) => groupOf(x) === id) })).filter((g) => g.items.length);
}

/** Pure. The nodes with records they could not load. `stale`: said before the contact was lost. */
export const brokenOf = (nodes: ConstructNode[]) => nodes.filter((n) => n.broken.length).map((n) => ({ id: n.id, name: n.name, stale: n.error !== null, records: n.broken }));

/** Pure. Does it wait for the user: a yes to rights, an event only a person can settle. */
export const needsUser = (b: Construct) => b.attention > 0 || b.asks.length > 0 || !!b.chat?.asks;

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

/** Pure. The strip's note (#74): how many are active; failed before waiting for the user. */
export function noteOf(nodes: ConstructNode[]): { count: number; alarm: { kind: "failed" | "input"; text: string } | null } {
  const all = grouped(nodes);
  const n = (id: Group) => all.find((g) => g.id === id)?.items.length ?? 0;
  const failed = n("failed");
  const asking = all.filter((g) => g.id !== "unknown").flatMap((g) => g.items).filter((x) => needsUser(x.bot)).length;
  const alarm = failed || asking ? { kind: failed ? "failed" as const : "input" as const, text: [failed && wording.constructs.nFailed(failed), asking && wording.constructs.nAsking(asking)].filter(Boolean).join(" · ") } : null;
  return { count: n("active"), alarm };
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
  if (b.state === "failed") return b.reason ?? w.failed;
  if (b.trial === "running") return w.onTrial;
  if (b.asks.length) return w.asksFor(b.asks[0].wants.join(", "));
  if (b.attention) return w.unsettled(b.attention);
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
  if (x.bot.asks.length || x.bot.attention) return "details";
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

/**
 * Does what an agent of node `source` asked of another one. `move`: asks the user first (an
 * agent's word does not carry a bot with its rights to another machine).
 */
export async function relayed(p: { call: Call; source: string; deck: string; job: RelayJob; nodes: { id: string; name: string }[]; move: (id: string, from: string, to: string) => Promise<unknown> }): Promise<void> {
  const { job, source } = p;
  if (!(await p.call(source, "relay.take", { relay_id: job.id, deck: p.deck })).taken) return;
  const answer: Record<string, unknown> = { relay_id: job.id };
  try {
    const node = nodeNamed(p.nodes, job.node, source);
    if (job.method === "move") answer.result = await p.move(String(job.params.id), node, nodeNamed(p.nodes, String(job.params.to ?? ""), source));
    else answer.result = await p.call(node, job.method, { ...job.params, ...(job.method === "create" ? { foreign: node !== source, made_by: null } : {}) });
  } catch (e) { answer.error = { code: "failed", message: message(e) }; }
  await p.call(source, "relay.answer", answer);
}

/** Pure. What the button and a free request in a MAIN chat both start (#71). */
export const newConstructText = (wish: string) =>
  `${wish.trim()}\n\n(A bot of a deck-server node is wanted: a construct. Hand it to a worker; it begins with \`deck-server construct help\`.)`;
