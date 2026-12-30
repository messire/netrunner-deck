/**
 * Live state of a headless Claude Code session (deck-server's
 * `deck-server agent`, docs/adr/0003-headless-claude.md): the node's record
 * of it, and for the chat on screen what its own stream adds
 * (docs/adr/0017-node-sync.md; on an older server the lines of
 * `deck.agent.subscribe`). Pure: the Rust side hands over records and lines,
 * this module decides what they mean; `nodeStore.ts` keeps them.
 *
 * The conversation itself still comes from the transcript (`transcript.ts`);
 * this is what the transcript does not carry: the text being written right
 * now, the questions waiting for an answer (permission, AskUserQuestion,
 * plan approval), the status, model and permission mode, the session's
 * slash commands and models, and what the `claude` process said on stderr.
 */
import { wording } from "./lexicon/copy";
import type { AgentRecord } from "./node";

export type AgentStatus = "idle" | "working" | "blocked";

/** A `can_use_tool` request from Claude Code, waiting for an answer. */
export interface Ask {
  requestId: string;
  tool: string;
  input: Record<string, unknown>;
  /** Claude Code's one-line summary (e.g. the file name). */
  description: string;
  /** Rules Claude Code offers to remember ("always allow …"), passed back as `updatedPermissions`. */
  suggestions: unknown[];
  toolUseId: string;
  /** Its input is not here yet. */
  more: boolean;
  /** The server is there and waits for it: only then may it be answered. */
  answerable: boolean;
}

export interface SlashCommand { name: string; description: string; argumentHint: string }
export interface ModelChoice { value: string; displayName: string; description: string }
export interface Note { kind: "log" | "error"; text: string }

/**
 * A sub-agent (or other task: a background shell, a workflow) the session
 * started, as the stream reports it: `system` events `task_started`,
 * `task_progress`, `task_notification` and `task_updated`.
 */
export interface LiveTask {
  id: string;
  /** The `Agent`/`Bash` call that started it (matches the transcript). */
  toolUseId: string;
  description: string;
  /** subagent_type, workflow name or task type. */
  type: string;
  taskType: string;
  background: boolean;
  /** running, or how it ended: completed / failed / stopped / killed. */
  status: string;
  lastTool: string;
  summary: string;
  tokens: number | null;
  toolUses: number | null;
  durationMs: number | null;
  prompt: string;
  depth: number;
  /** When Deck first saw it (ms). */
  since: number;
  ended: number | null;
}

export const MAX_TASKS = 300;

/** A message of the agent that is written, until the transcript has it. Without words (only tool calls) it still says how far the transcript is. */
export interface Said { uuid: string; id: string; text: string }

/** A user message as `claude` said it again; `uuid`: the one it was sent with, when its server and host pass that on. */
export interface Echo { uuid: string; text: string }

export interface AgentLive {
  epoch: string;
  seq: number;
  /** The host is connected to its server (it relays `claude`). */
  connected: boolean;
  /** Deck's own link to the server's stream is down (message), or null. */
  linkError: string | null;
  busy: boolean;
  /** The stream showed the running turn: with `init`, or by what it writes. */
  begun: boolean;
  asks: Ask[];
  sessionId: string | null;
  model: string | null;
  permissionMode: string | null;
  /** Text of the message being written, until it is finished. */
  streaming: string;
  /** The newest finished messages, oldest first. */
  said: Said[];
  /** The model is thinking (a thinking block is open). */
  thinking: boolean;
  commands: SlashCommand[];
  models: ModelChoice[];
  /** `claude` process: running, exited (detail = exit code), or not seen yet. */
  host: { state: "running" | "exited" | ""; detail: string | null };
  /** Recent stderr lines and failed results, newest last. */
  notes: Note[];
  /** `claude` has no usable login on its machine (no token, or the API refused it): the chat offers sign-in. Another refusal has another id. */
  auth: string | null;
  /** Sub-agents and other tasks of the session, by task id. */
  tasks: Record<string, LiveTask>;
  /** What the stream says about limits (ADR 0007 meter): the model's context window and the plan's 5-hour use, when known. */
  meter: { contextWindow: number | null; fiveHourPct: number | null };
  /** The user messages `claude` echoed back (it took them): how many so far, and the newest, newest last. */
  echo: { n: number; last: Echo[] };
  /** The message `claude` began with and is not done with, "" when none (only the whole stream of an older server says it): `/compact` is echoed at its end. */
  onto: string;
}

export const MAX_NOTES = 30;
const MAX_ECHOES = 20;
const MAX_SAID = 60;

export function emptyAgent(epoch = ""): AgentLive {
  return {
    epoch, seq: 0, connected: false, linkError: null, busy: false, begun: false, asks: [], sessionId: null, model: null,
    permissionMode: null, streaming: "", said: [], thinking: false, commands: [], models: [], host: { state: "", detail: null }, notes: [],
    auth: null, tasks: {}, meter: { contextWindow: null, fiveHourPct: null }, echo: { n: 0, last: [] }, onto: "",
  };
}

export function agentStatus(a: AgentLive): AgentStatus {
  return a.asks.length ? "blocked" : a.busy ? "working" : "idle";
}

const str = (v: unknown): string => (typeof v === "string" ? v : "");
const rec = (v: unknown): Record<string, unknown> | null => (typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Record<string, unknown>) : null);

const note = (a: AgentLive, n: Note): Note[] => [...a.notes, n].slice(-MAX_NOTES);

/** Failed-result notes (e.g. "You've hit your limit") are stale once the agent moves on or the account changes. */
export function clearErrors(a: AgentLive): AgentLive {
  return a.notes.some((n) => n.kind === "error") ? { ...a, notes: a.notes.filter((n) => n.kind !== "error") } : a;
}
const num = (v: unknown): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);

/** A `task_*` system event applied to the task list. */
function applyTask(tasks: Record<string, LiveTask>, msg: Record<string, unknown>, now: number): Record<string, LiveTask> {
  const id = str(msg.task_id);
  if (!id) return tasks;
  const old = tasks[id];
  const base: LiveTask = old ?? {
    id, toolUseId: "", description: "", type: "", taskType: "", background: false, status: "running", lastTool: "", summary: "",
    tokens: null, toolUses: null, durationMs: null, prompt: "", depth: 0, since: now, ended: null,
  };
  const t: LiveTask = { ...base, toolUseId: str(msg.tool_use_id) || base.toolUseId, description: str(msg.description) || base.description };
  const usage = rec(msg.usage);
  if (usage) {
    t.tokens = num(usage.total_tokens) ?? t.tokens;
    t.toolUses = num(usage.tool_uses) ?? t.toolUses;
    t.durationMs = num(usage.duration_ms) ?? t.durationMs;
  }
  switch (msg.subtype) {
    case "task_started":
      t.type = str(msg.subagent_type) || str(msg.workflow_name) || t.type;
      t.taskType = str(msg.task_type) || t.taskType;
      t.background = msg.is_backgrounded === true || t.background;
      t.prompt = str(msg.prompt) || t.prompt;
      t.depth = num(msg.spawn_depth) ?? t.depth;
      t.status = "running"; t.ended = null;
      break;
    case "task_progress":
      t.type = t.type || str(msg.subagent_type);
      t.lastTool = str(msg.last_tool_name) || t.lastTool;
      t.summary = str(msg.summary) || t.summary;
      break;
    case "task_notification":
      t.status = str(msg.status) || "completed";
      t.summary = str(msg.summary) || t.summary;
      t.durationMs = num(msg.duration_ms) ?? t.durationMs;
      t.ended = t.ended ?? now;
      break;
    case "task_updated": {
      const patch = rec(msg.patch);
      if (!patch) return tasks;
      const st = str(patch.status);
      if (st) {
        t.status = st === "pending" ? "running" : st;
        if (t.status !== "running") t.ended = t.ended ?? now;
      }
      if (patch.is_backgrounded === true) t.background = true;
      t.description = str(patch.description) || t.description;
      break;
    }
    default:
      return tasks;
  }
  const next = { ...tasks, [id]: t };
  const ids = Object.keys(next);
  if (ids.length > MAX_TASKS) for (const k of ids.slice(0, ids.length - MAX_TASKS)) delete next[k];
  return next;
}

/** Tasks still marked running when their `claude` is gone did not finish. */
const stopAll = (tasks: Record<string, LiveTask>, now: number): Record<string, LiveTask> => {
  if (!Object.values(tasks).some((t) => t.status === "running")) return tasks;
  const out: Record<string, LiveTask> = {};
  for (const [k, t] of Object.entries(tasks)) out[k] = t.status === "running" ? { ...t, status: "stopped", ended: now } : t;
  return out;
};

/** A user turn echoed back (not a tool result). */
function isUserTurn(msg: Record<string, unknown>): boolean {
  const content = rec(msg.message)?.content;
  if (typeof content === "string") return !isLocalCommandOutput(content);
  return Array.isArray(content) && !content.some((b) => rec(b)?.type === "tool_result" || isLocalCommandOutput(str(rec(b)?.text)));
}

/** The text of a user message event (its text parts). */
function userMessageText(msg: Record<string, unknown>): string {
  const content = rec(msg.message)?.content;
  if (typeof content === "string") return content;
  return Array.isArray(content) ? content.map((b) => str(rec(b)?.text)).filter(Boolean).join("\n") : "";
}

/** What a slash command such as `/model` printed, echoed back as a user message: no turn follows it. */
const isLocalCommandOutput = (text: string): boolean => text.trimStart().startsWith("<local-command-");

const objects = (v: unknown): Record<string, unknown>[] => (Array.isArray(v) ? v.map(rec).filter((x): x is Record<string, unknown> => !!x) : []);
export const commandsOf = (v: unknown): SlashCommand[] =>
  objects(v).filter((c) => !!str(c.name)).map((c) => ({ name: str(c.name), description: str(c.description), argumentHint: str(c.argumentHint) }));
export const modelsOf = (v: unknown): ModelChoice[] =>
  objects(v).filter((m) => !!str(m.value)).map((m) => ({ value: str(m.value), displayName: str(m.displayName) || str(m.value), description: str(m.description) }));

/** A finished message of the agent: what was being written is now this. */
function finished(a: AgentLive, msg: Record<string, unknown>): AgentLive {
  if (msg.parent_tool_use_id) return a; // a sub-agent's
  const message = rec(msg.message);
  const text = objects(message?.content).filter((b) => b.type === "text").map((b) => str(b.text)).filter((t) => t.trim()).join("\n\n");
  const uuid = str(msg.uuid);
  if ((!uuid && !text) || (uuid && a.said.some((x) => x.uuid === uuid))) return a;
  return { ...a, said: [...a.said, { uuid, id: str(message?.id), text }].slice(-MAX_SAID), streaming: text ? "" : a.streaming };
}

/** One event (`msg` of a stream) applied to the state; `event` names it among all of its session. */
export function applyMsg(a: AgentLive, msg: Record<string, unknown>, now = Date.now(), event = `${a.epoch}/${a.seq + 1}`): AgentLive {
  const type = str(msg.type);
  const sid = str(msg.session_id);
  let next: AgentLive = sid && sid !== a.sessionId ? { ...a, sessionId: sid } : a;
  // Another session in the same pane: what the one before said is not in this one's transcript.
  if (a.sessionId && next !== a) next = { ...next, said: [], streaming: "" };
  switch (type) {
    case "system":
      if (msg.subtype === "init") {
        next = { ...next, begun: true, model: str(msg.model) || next.model, permissionMode: str(msg.permissionMode) || next.permissionMode };
      } else if (str(msg.subtype).startsWith("task_")) {
        const tasks = applyTask(next.tasks, msg, now);
        if (tasks !== next.tasks) next = { ...next, tasks };
      }
      return next;
    case "control_response": {
      const response = rec(msg.response);
      if (response?.request_id !== "deck-init" || response.subtype !== "success") return next;
      const body = rec(response.response);
      const commands = Array.isArray(body?.commands) ? commandsOf(body.commands) : next.commands;
      // Claude Code says which credential it found; "none" = not signed in.
      // Signed in, the account carries the email and no tokenSource.
      const account = rec(body?.account);
      if (account) next = { ...next, auth: str(account.tokenSource) === "none" && !str(account.email) && !str(account.apiKeySource) ? event : null };
      const models = Array.isArray(body?.models) ? modelsOf(body.models) : next.models;
      return { ...next, commands, models };
    }
    case "control_request": {
      const req = rec(msg.request);
      const id = str(msg.request_id);
      if (req?.subtype !== "can_use_tool" || !id || next.asks.some((x) => x.requestId === id)) return next;
      const ask: Ask = {
        requestId: id, tool: str(req.tool_name), input: rec(req.input) ?? {}, description: str(req.description),
        suggestions: Array.isArray(req.permission_suggestions) ? req.permission_suggestions : [], toolUseId: str(req.tool_use_id),
        more: false, answerable: true,
      };
      return { ...next, asks: [...next.asks, ask] };
    }
    case "deck_resolved":
    case "control_cancel_request": {
      const id = str(msg.request_id);
      return next.asks.some((x) => x.requestId === id) ? { ...next, asks: next.asks.filter((x) => x.requestId !== id) } : next;
    }
    case "stream_event": {
      const ev = rec(msg.event);
      next = next.busy && next.begun ? next : { ...next, busy: true, begun: true };
      switch (str(ev?.type)) {
        case "message_start":
          return { ...clearErrors(next), streaming: "", thinking: false };
        case "content_block_start": {
          const kind = str(rec(ev?.content_block)?.type);
          if (kind === "thinking") return { ...next, thinking: true };
          if (kind === "text") return { ...next, thinking: false, streaming: next.streaming ? `${next.streaming}\n\n` : "" };
          return { ...next, thinking: false };
        }
        case "content_block_delta": {
          const d = rec(ev?.delta);
          if (d?.type === "text_delta") return { ...next, streaming: next.streaming + str(d.text) };
          return next;
        }
        case "message_stop":
          return { ...next, thinking: false };
        default:
          return next;
      }
    }
    case "assistant":
      if (msg.error === "authentication_failed") return { ...next, busy: true, auth: event };
      if (msg.error) return next.busy ? next : { ...next, busy: true };
      next = finished(clearErrors(next), msg);
      return next.busy && next.begun ? next : { ...next, busy: true, begun: true };
    // A message it had taken before was sent again: it is echoed, and no turn follows.
    case "command_lifecycle":
      if (msg.state === "started") return { ...next, onto: str(msg.command_uuid) };
      if ((msg.state === "completed" || msg.state === "cancelled") && next.onto === str(msg.command_uuid) && next.onto) next = { ...next, onto: "" };
      return !next.begun && next.busy && msg.state === "completed" ? { ...next, busy: false } : next;
    case "user":
      return isUserTurn(msg) && !msg.parent_tool_use_id ? { ...clearErrors(next), busy: true, streaming: "", echo: { n: next.echo.n + 1, last: [...next.echo.last, { uuid: str(msg.uuid), text: userMessageText(msg) }].slice(-MAX_ECHOES) } } : next;
    case "rate_limit_event": {
      const info = rec(msg.rate_limit_info);
      const u = num(info?.utilization);
      const type = str(info?.rateLimitType);
      if (u === null || (type && type !== "five_hour")) return next;
      return { ...next, meter: { ...next.meter, fiveHourPct: u <= 1 ? u * 100 : u } };
    }
    case "result": {
      const windows = Object.values(rec(msg.modelUsage) ?? {}).map((m) => num(rec(m)?.contextWindow) ?? 0);
      const window = windows.length ? Math.max(...windows) : 0;
      if (window) next = { ...next, meter: { ...next.meter, contextWindow: window } };
      const failed = msg.is_error === true || (str(msg.subtype) !== "" && str(msg.subtype) !== "success");
      const text = str(msg.result) || str(msg.subtype);
      // The written text stays until the transcript shows it (the chat hides it then).
      return {
        ...next, busy: false, begun: false, asks: [], thinking: false, onto: "",
        notes: failed && text ? note(next, { kind: "error", text }) : next.notes,
        auth: failed ? next.auth : null,
      };
    }
    case "deck_settings": {
      const out = { ...next };
      if ("model" in msg) out.model = typeof msg.model === "string" ? msg.model : null;
      if (typeof msg.permission_mode === "string") out.permissionMode = msg.permission_mode;
      return out;
    }
    case "deck_host": {
      const state = str(msg.state);
      const detail = typeof msg.detail === "string" ? msg.detail : null;
      if (state === "log") return detail ? { ...next, notes: note(next, { kind: "log", text: detail }) } : next;
      // A fresh `claude` (e.g. restarted after a sign-in) has not failed yet; its init says again if it has no login.
      if (state === "running") return { ...next, host: { state: "running", detail: null }, onto: "", auth: null };
      if (state === "exited") return { ...next, host: { state: "exited", detail }, onto: "", busy: false, begun: false, asks: [], streaming: "", thinking: false, tasks: stopAll(next.tasks, now) };
      return next;
    }
    default:
      return next;
  }
}

/**
 * One line of the subscription (or Deck's own `deck.agent.link` note) applied
 * to the pane's state. `undefined` state = not seen yet.
 */
export function foldAgentLine(prev: AgentLive | undefined, line: unknown): AgentLive {
  const a = prev ?? emptyAgent();
  const o = rec(line);
  if (!o) return a;
  const result = rec(o.result);
  if (result) {
    // The subscription's head: the server's summary of the pane.
    const epoch = str(result.epoch);
    const base = epoch && epoch !== a.epoch ? emptyAgent(epoch) : a;
    return {
      ...base,
      linkError: null,
      connected: result.connected === true,
      sessionId: str(result.session_id) || base.sessionId,
      model: str(result.model) || base.model,
      permissionMode: str(result.permission_mode) || base.permissionMode,
      meter: {
        contextWindow: num(rec(result.meter)?.context_window) ?? base.meter.contextWindow,
        fiveHourPct: num(rec(result.meter)?.five_hour_pct) ?? base.meter.fiveHourPct,
      },
    };
  }
  const data = rec(o.data);
  switch (o.event) {
    case "deck.agent.reset":
      return { ...emptyAgent(str(data?.epoch)), connected: true };
    case "deck.agent.link":
      return { ...a, linkError: str(data?.error) || wording.errors.noReason };
    case "deck.agent.event": {
      const msg = rec(data?.msg);
      const seq = typeof data?.seq === "number" ? data.seq : 0;
      const epoch = str(data?.epoch);
      if (!msg) return a;
      // Replays after a reconnect can repeat what was already applied.
      if (epoch === a.epoch && seq <= a.seq) return a;
      const base = epoch && epoch !== a.epoch ? emptyAgent(epoch) : a;
      return { ...applyMsg(base, msg, undefined, `${epoch || base.epoch}/${seq}`), seq, epoch: epoch || base.epoch, connected: true, linkError: null };
    }
    default:
      return a;
  }
}

/** The chat on screen, as its stream says it; `older`: the whole `deck.agent.subscribe`. */
export interface ChatLive { older: boolean; live: AgentLive }

const metered = (a: AgentLive, meter: unknown): AgentLive["meter"] => ({
  contextWindow: num(rec(meter)?.context_window) ?? a.meter.contextWindow,
  fiveHourPct: num(rec(meter)?.five_hour_pct) ?? a.meter.fiveHourPct,
});

/** One line of `deck.agent.chat` (or Deck's own about it) applied to the state. */
function foldChatLine(a: AgentLive, line: unknown): AgentLive {
  const o = rec(line);
  if (!o) return a;
  if (rec(o.result)) return a.linkError ? { ...a, linkError: null } : a;
  const data = rec(o.data);
  const event = (at: AgentLive, e: Record<string, unknown> | null): AgentLive => {
    const seq = num(e?.seq) ?? 0, msg = rec(e?.msg);
    return !msg || seq <= at.seq ? at : { ...applyMsg(at, msg, undefined, `${at.epoch}/${seq}`), seq };
  };
  switch (o.event) {
    case "deck.chat.snapshot": {
      const epoch = str(data?.epoch);
      // Resumed: only what came after the last one that is here.
      let next = data?.resumed === true && epoch === a.epoch ? a : emptyAgent(epoch);
      next = { ...next, linkError: null, connected: true, meter: metered(next, data?.meter) };
      for (const e of objects(data?.events)) next = event(next, e);
      return { ...next, seq: Math.max(next.seq, num(data?.seq) ?? 0) };
    }
    case "deck.chat.event": return { ...event(a, data), linkError: null };
    case "deck.chat.link": return { ...a, linkError: str(data?.error) || wording.errors.noReason };
    // The server answers, so the link is there; the chat's host is not yet (just started, or the server was): the Rust side asks again by itself.
    case "deck.chat.absent": return a.linkError ? { ...a, linkError: null } : a;
    case "deck.chat.closed": return { ...a, connected: false };
    default: return a;
  }
}

/** Lines of the chat on screen applied to it: one new state for all of them. */
export function foldChat(prev: ChatLive | undefined, older: boolean, lines: readonly unknown[]): ChatLive {
  let live = prev && prev.older === older ? prev.live : emptyAgent();
  for (const line of lines) {
    // Deck's own lines are the same for both.
    const own = str(rec(line)?.event).startsWith("deck.chat.");
    live = older && !own ? foldAgentLine(live, line) : foldChatLine(live, line);
  }
  return { older, live };
}

/** What the node's record says of a chat, on screen or not. */
export function liveOf(r: AgentRecord): AgentLive {
  return {
    ...emptyAgent(),
    connected: r.connected === true && !r.away,
    busy: r.status === "working" || r.status === "blocked",
    asks: (r.asks ?? []).map((k) => ({
      requestId: k.request_id, tool: k.tool ?? "", input: rec(k.input) ?? {}, description: str(k.description) || str(k.title),
      suggestions: Array.isArray(k.suggestions) ? k.suggestions : [], toolUseId: str(k.tool_use_id),
      more: k.input === undefined, answerable: k.answerable === true && k.input !== undefined,
    })),
    sessionId: r.session || null, model: r.model || null, permissionMode: r.mode || null,
    host: r.host ? { state: r.host.state, detail: r.host.detail ?? null } : { state: "", detail: null },
    notes: (r.notes ?? []).map((n) => ({ kind: n.kind === "error" ? "error" : "log", text: n.text })),
    auth: r.auth?.id ?? null,
  };
}

/** The chat on screen: its record, and what only its own stream says; `there`: its server answers now. */
export function withChat(base: AgentLive | undefined, chat: ChatLive | undefined, there = true): AgentLive | undefined {
  if (!chat) return base;
  // Its record is of another session (already, or still): what is written there is not of this one.
  const other = !!base?.sessionId && !!chat.live.sessionId && base.sessionId !== chat.live.sessionId;
  const c = other && !chat.older ? { ...chat.live, said: [], streaming: "" } : chat.live;
  if (!base && !chat.older) return { ...emptyAgent(), linkError: c.linkError };
  const { streaming, said, thinking, tasks, echo, linkError, epoch, seq } = c;
  const details = { ...(base ?? emptyAgent()), streaming, said, thinking, tasks, echo, linkError, epoch, seq, meter: c.meter };
  if (!chat.older) return { ...details, notes: [...details.notes, ...c.notes.filter((n) => n.kind === "log" && !details.notes.some((x) => x.text === n.text))].slice(-MAX_NOTES) };
  // An older server's list is a poll: once its stream came, that one knows better.
  if (!c.epoch) return details;
  return {
    ...details, connected: c.connected, busy: c.busy, asks: there ? c.asks : c.asks.map((k) => ({ ...k, answerable: false })),
    sessionId: c.sessionId ?? details.sessionId, model: c.model ?? details.model, permissionMode: c.permissionMode ?? details.permissionMode,
    commands: c.commands, models: c.models, host: c.host, notes: c.notes, auth: c.auth,
  };
}

/** Of the finished messages those the transcript does not show yet: whatever is before one that it has, it has too. */
export function unread(said: readonly Said[], has: (s: Said) => boolean): Said[] {
  let from = said.length;
  while (from > 0 && !has(said[from - 1])) from--;
  return said.slice(from).filter((s) => s.text);
}

/** The user messages echoed since there were `seen`, oldest first; all of them once the count began anew. */
export function echoesSince(a: AgentLive, seen: number): Echo[] {
  const fresh = a.echo.n >= seen ? a.echo.n - seen : a.echo.n;
  return a.echo.last.slice(Math.max(0, a.echo.last.length - fresh));
}

/** deck-server panes run `deck-server agent` and report this agent label. */
export const HEADLESS_AGENT = "deck-claude";
export const isHeadlessAgent = (agent: string | null | undefined) => (agent ?? "").toLowerCase() === HEADLESS_AGENT;

/** Claude Code's permission modes (`claude --permission-mode`); `manual` is reported back as `default`. */
export const PERMISSION_MODES = ["default", "acceptEdits", "plan", "auto", "dontAsk", "bypassPermissions"] as const;
export type PermissionMode = (typeof PERMISSION_MODES)[number];
export const MODE_TITLE: Record<string, string> = {
  default: "MANUAL", manual: "MANUAL", acceptEdits: "ACCEPT EDITS", plan: "PLAN", auto: "AUTO", dontAsk: "DON'T ASK", bypassPermissions: "BYPASS",
};
/** What each mode does, for the mode menu. */
export const MODE_HINT: Record<string, string> = {
  default: "asks before edits and commands",
  acceptEdits: "edits files without asking, asks for commands",
  plan: "plans only, changes nothing",
  auto: "decides by itself what needs asking",
  dontAsk: "never asks; what would need a yes is refused",
  bypassPermissions: "runs everything without asking",
};
/** The next mode in the CLI's own Shift+Tab order. */
export function nextMode(mode: string | null): PermissionMode {
  const order: PermissionMode[] = ["default", "acceptEdits", "plan"];
  const i = order.indexOf((mode ?? "default") as PermissionMode);
  return order[(i + 1) % order.length];
}

// ---- answers ----------------------------------------------------------------

/** Allow, as asked (or with an edited input, e.g. AskUserQuestion's answers). */
export function allow(ask: Ask, input: Record<string, unknown> = ask.input, remember = false): Record<string, unknown> {
  const r: Record<string, unknown> = { behavior: "allow", updatedInput: input };
  if (remember && ask.suggestions.length) r.updatedPermissions = ask.suggestions;
  return r;
}

export function deny(message = "The user declined."): Record<string, unknown> {
  return { behavior: "deny", message };
}

export interface Question { question: string; header: string; multiSelect: boolean; options: { label: string; description: string }[] }

/** AskUserQuestion's questions, as the tool input carries them. */
export function questionsOf(ask: Ask): Question[] {
  const qs = ask.input.questions;
  if (!Array.isArray(qs)) return [];
  return qs.map(rec).filter((q): q is Record<string, unknown> => !!q && !!str(q.question)).map((q) => ({
    question: str(q.question), header: str(q.header), multiSelect: q.multiSelect === true,
    options: Array.isArray(q.options) ? q.options.map(rec).filter((o): o is Record<string, unknown> => !!o).map((o) => ({ label: str(o.label), description: str(o.description) })) : [],
  }));
}

/** The answer to AskUserQuestion: the input with `answers` (question → label, several joined by ", "). */
export function answerQuestions(ask: Ask, picked: Record<string, string[]>): Record<string, unknown> {
  const answers: Record<string, string> = {};
  for (const q of questionsOf(ask)) {
    const p = (picked[q.question] ?? []).map((s) => s.trim()).filter(Boolean);
    if (p.length) answers[q.question] = p.join(", ");
  }
  return allow(ask, { ...ask.input, answers });
}

/** What a permission card shows for a tool's input: one headline and an optional body. */
export function askSummary(ask: Ask): { head: string; body: string } {
  const i = ask.input;
  switch (ask.tool) {
    case "Bash": return { head: str(i.description) || "run a command", body: str(i.command) };
    case "Write": return { head: `write ${str(i.file_path)}`, body: str(i.content).slice(0, 4000) };
    case "Edit": return { head: `edit ${str(i.file_path)}`, body: [str(i.old_string) && `- ${str(i.old_string)}`, str(i.new_string) && `+ ${str(i.new_string)}`].filter(Boolean).join("\n").slice(0, 4000) };
    case "MultiEdit": return { head: `edit ${str(i.file_path)}`, body: "" };
    case "NotebookEdit": return { head: `edit ${str(i.notebook_path)}`, body: str(i.new_source).slice(0, 4000) };
    case "WebFetch": return { head: `fetch ${str(i.url)}`, body: str(i.prompt) };
    case "WebSearch": return { head: `search “${str(i.query)}”`, body: "" };
    case "ExitPlanMode": return { head: "the plan is ready", body: str(i.plan) };
    default: return { head: ask.description || ask.tool, body: Object.keys(i).length ? JSON.stringify(i, null, 2).slice(0, 4000) : "" };
  }
}
