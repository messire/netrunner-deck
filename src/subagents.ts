/**
 * The session's sub-agents for the chat's AGENTS panel: what the transcript
 * says (every `Agent`/`Task` call and background `Bash`, and the
 * `<task-notification>` that ends a background one), joined with what the
 * live stream adds for a headless pane (`task_*` events: the tool being
 * used, tokens, nested agents). Pure.
 */
import type { LiveTask } from "./agent";
import type { ChatItem, TaskNote } from "./transcript";
import { firstLineOf, withoutMarks } from "./elided";

export type SubState = "running" | "done" | "failed" | "stopped";

export interface SubAgent {
  key: string;
  kind: "agent" | "shell" | "task";
  /** subagent_type (general-purpose, Explore, …), or what kind of task. */
  type: string;
  label: string;
  prompt: string;
  background: boolean;
  state: SubState;
  since: number;
  ended: number | null;
  lastTool: string;
  /** What it reported (or is doing, while running). */
  summary: string;
  tokens: number | null;
  toolUses: number | null;
  durationMs: number | null;
  depth: number;
}

const str = (v: unknown): string => (typeof v === "string" ? v : "");
const rec = (v: unknown): Record<string, unknown> | null => (typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Record<string, unknown>) : null);

export function stateOf(status: string): SubState {
  switch (status) {
    case "completed": case "done": case "success": return "done";
    case "failed": case "error": return "failed";
    case "stopped": case "killed": case "cancelled": return "stopped";
    default: return "running";
  }
}

const firstLine = (s: string) => firstLineOf(s).slice(0, 120);

export function subAgents(items: ChatItem[], notes: TaskNote[], live?: Record<string, LiveTask>): SubAgent[] {
  const noteBy = new Map<string, TaskNote>();
  for (const n of notes) { if (n.toolUseId) noteBy.set(n.toolUseId, n); if (n.taskId) noteBy.set(n.taskId, n); }
  const liveTasks = Object.values(live ?? {});
  const liveBy = new Map<string, LiveTask>();
  for (const t of liveTasks) { if (t.toolUseId) liveBy.set(t.toolUseId, t); liveBy.set(t.id, t); }
  const used = new Set<string>();
  const out: SubAgent[] = [];

  for (const it of items) {
    if (it.kind !== "tools") continue;
    for (const c of it.calls) {
      const input = rec(c.input) ?? {};
      const isAgent = c.name === "Agent" || c.name === "Task";
      const result = c.result ?? "";
      const isShell = c.name === "Bash" && (input.run_in_background === true || /running in background/i.test(result));
      if (!isAgent && !isShell) continue;
      const background = input.run_in_background === true || /^Async agent launched/.test(result) || isShell;
      const taskId = /agentId:\s*([\w-]+)/.exec(result)?.[1] ?? /with ID:\s*([\w-]+)/.exec(result)?.[1] ?? "";
      const note = noteBy.get(c.id) ?? (taskId ? noteBy.get(taskId) : undefined);
      let state: SubState;
      if (c.result === undefined) state = "running";
      else if (c.isError) state = "failed";
      else if (!background) state = "done";
      else state = note ? stateOf(note.status) : "running";
      const a: SubAgent = {
        key: c.id, kind: isAgent ? "agent" : "shell", type: isAgent ? str(input.subagent_type) || "general-purpose" : "shell",
        label: isAgent ? str(input.description) || firstLine(str(input.prompt)) || c.name : str(input.description) || firstLine(str(input.command)),
        prompt: withoutMarks(isAgent ? str(input.prompt) : str(input.command)), background, state, since: c.ts, ended: note?.ts ?? null,
        lastTool: "", summary: note ? withoutMarks(note.summary) : (!background && c.result !== undefined ? firstLine(result) : ""),
        tokens: null, toolUses: null, durationMs: null, depth: 0,
      };
      const t = liveBy.get(c.id) ?? (taskId ? liveBy.get(taskId) : undefined);
      if (t) { used.add(t.id); overlay(a, t); }
      out.push(a);
    }
  }
  for (const t of liveTasks) {
    if (used.has(t.id)) continue;
    const kind = t.taskType === "local_bash" ? "shell" : /agent/.test(t.taskType) || t.type ? "agent" : "task";
    const a: SubAgent = {
      key: t.id, kind, type: t.type || t.taskType || "task", label: t.description || t.id, prompt: t.prompt, background: t.background,
      state: "running", since: t.since, ended: null, lastTool: "", summary: "", tokens: null, toolUses: null, durationMs: null, depth: t.depth,
    };
    overlay(a, t);
    out.push(a);
  }
  // Running first, each group in the order they started.
  return out.map((a, i) => ({ a, i })).sort((x, y) => Number(x.a.state !== "running") - Number(y.a.state !== "running") || x.i - y.i).map((x) => x.a);
}

/** Live details over a transcript entry; an end seen by either side wins. */
function overlay(a: SubAgent, t: LiveTask) {
  const ls = stateOf(t.status);
  if (a.state === "running" && ls !== "running") { a.state = ls; a.ended = a.ended ?? t.ended; }
  a.lastTool = t.lastTool || a.lastTool;
  a.summary = t.summary || a.summary;
  a.tokens = t.tokens ?? a.tokens;
  a.toolUses = t.toolUses ?? a.toolUses;
  a.durationMs = t.durationMs ?? a.durationMs;
  a.prompt = a.prompt || t.prompt;
  a.background = a.background || t.background;
  a.depth = t.depth || a.depth;
  if (a.type === "general-purpose" && t.type) a.type = t.type;
}

/** `12k`, `1.2M` */
export const fmtTokens = (n: number) => (n < 1000 ? String(n) : n < 1_000_000 ? `${Math.round(n / 1000)}k` : `${(n / 1_000_000).toFixed(1)}M`);
