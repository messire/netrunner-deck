/**
 * PREFERENCES › ICE and › CYBERWARE: what each deck-server says about its
 * checks of agents' commands (`deck.guard.*`, ADR 0009) and its plugins
 * (Herdr's `plugin.*`). Deck only shows them and passes the user's switches
 * on; every decision is the server's.
 */

export interface IceRule {
  id: string;
  action: "deny" | "ask";
  tools: string;
  patterns: string[];
  reason: string;
  builtin: boolean;
  on: boolean;
}

export interface IceLock { pane_id: string; since_ms: number; reason: string }

export interface IceState {
  enabled: boolean;
  rules: IceRule[];
  problems: string[];
  locked: IceLock[];
  file: string;
}

/** Pure. The `off` list after switching one rule. */
export function toggledOff(rules: IceRule[], id: string): string[] {
  return rules.filter((r) => (r.id === id ? r.on : !r.on)).map((r) => r.id);
}

/** Pure. A server too old (or a Herdr) to know the method: not an error to show as such. */
export function unknownMethod(error: string): boolean {
  return /unknown (variant|method)|invalid request|unknown machine method/i.test(error);
}

export interface PluginInfo {
  plugin_id: string;
  name: string;
  version: string;
  description?: string | null;
  plugin_root: string;
  enabled: boolean;
  startup?: { command: string[] }[];
  events?: { on: string }[];
  actions?: { id: string; title: string }[];
  warnings?: string[];
}

export interface PluginLog {
  log_id: string;
  plugin_id: string;
  event?: string | null;
  action_id?: string | null;
  command?: string[];
  status: string;
  started_unix_ms: number;
  exit_code?: number | null;
  stdout?: string | null;
  stderr?: string | null;
  error?: string | null;
}

/** Pure. What a plugin reacts to, in one line. */
export function pluginHooks(p: PluginInfo): string {
  const events = (p.events ?? []).map((e) => e.on);
  const actions = (p.actions ?? []).map((a) => a.title);
  return [...new Set(events)].concat(actions.length ? [`${actions.length} action${actions.length > 1 ? "s" : ""}`] : []).join(" · ");
}

/** Pure. How the startup commands a switched-on plugin has now do, each by its newest log: one that failed shows before those that run; null when none does either. */
export function pluginState(p: PluginInfo, logs: PluginLog[]): "running" | "failed" | null {
  if (!p.enabled) return null;
  const current = new Set((p.startup ?? []).map((s) => JSON.stringify(s.command)));
  const last = new Map<string, PluginLog>();
  for (const l of logs) {
    if (l.plugin_id !== p.plugin_id || l.event !== "startup") continue;
    const command = JSON.stringify(l.command ?? []);
    if (!current.has(command)) continue;
    const seen = last.get(command);
    if (!seen || seen.started_unix_ms <= l.started_unix_ms) last.set(command, l);
  }
  const states = [...last.values()].map((l) => l.status);
  return states.includes("failed") ? "failed" : states.includes("running") ? "running" : null;
}

/** Pure. The last lines of a plugin's command logs, newest first. */
export function logLines(logs: PluginLog[], max = 6): string[] {
  return [...logs]
    .sort((a, b) => b.started_unix_ms - a.started_unix_ms)
    .slice(0, max)
    .map((l) => {
      const what = l.event ?? l.action_id ?? "startup";
      const out = (l.error || l.stderr || l.stdout || "").trim().split("\n").pop() ?? "";
      const code = l.exit_code != null ? ` (${l.exit_code})` : "";
      return `${what}: ${l.status}${code}${out ? ` · ${out.slice(0, 160)}` : ""}`;
    });
}
