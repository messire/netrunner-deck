/** What the screens make of the tasks a node tells of (#142). Pure: no window, no node. */
import { span } from "./constructs";
import { untilText } from "./orch";
import { wording } from "./lexicon/copy";
import type { Choice, Effect, EffectTarget, PolicyFile, PolicyRules, Proof, Task, TaskHold, TaskShort } from "./tasks";

/** A node that has tasks. One without them is not in the list at all. `error`: no contact, `tasks` is what it said last. */
export interface TaskNode { id: string; name: string; error: string | null; /** Its clock is ahead by so much. */ skew: number; tasks: TaskShort[]; holds: TaskHold[] }
export type TaskGroup = "you" | "running" | "waiting" | "lost" | "over";
export const TASK_GROUPS: readonly TaskGroup[] = ["you", "running", "waiting", "lost", "over"];
/** `depth`: how far under its root; `group` is that of the whole tree, so a part never leaves its task. */
export interface PlacedTask { id: string; node: string; nodeName: string; lost: boolean; skew: number; t: TaskShort; depth: number; group: TaskGroup; /** So many answers it needs from the user now. */ asks: number }

export const isOver = (t: Pick<TaskShort, "at">) => t.at === "done" || t.at === "failed" || t.at === "cancelled";
/** The open questions of one task. A bot's are the bots' panel's. */
export const holdsOf = (n: Pick<TaskNode, "holds">, task: string) => n.holds.filter((h) => h.subject.of === "task" && h.subject.task === task);

/** What it stands still for that only the user can say, apart from its questions. */
export const stuckOn = (t: Pick<TaskShort, "at" | "wait">, holds: TaskHold[]): boolean => (t.at === "held" && t.wait?.on !== "user") || ((t.at === "held" || t.wait?.on === "user") && !isOver(t) && !holds.length);
const asksOf = (n: TaskNode, t: TaskShort) => { const holds = holdsOf(n, t.id); return holds.filter((h) => h.state === "open").length + (stuckOn(t, holds) ? 1 : 0); };

/**
 * Every task over every node, each tree together, roots by when they last moved. A part whose task is not in the list (it is
 * over, or its folder is closed to us) stands for itself: nothing is said of the one that is missing.
 */
export function placedTasks(nodes: TaskNode[]): PlacedTask[] {
  const trees = nodes.flatMap((n) => {
    const ids = new Set(n.tasks.map((t) => t.id)), under = new Map<string, TaskShort[]>();
    for (const t of n.tasks) if (t.parent && ids.has(t.parent)) under.set(t.parent, [...(under.get(t.parent) ?? []), t]);
    return n.tasks.filter((t) => !t.parent || !ids.has(t.parent)).map((root) => {
      const rows: { t: TaskShort; depth: number }[] = [], seen = new Set<string>();
      const walk = (t: TaskShort, depth: number) => { if (seen.has(t.id)) return; seen.add(t.id); rows.push({ t, depth }); for (const c of under.get(t.id) ?? []) walk(c, depth + 1); };
      walk(root, 0);
      const asks = rows.map((r) => asksOf(n, r.t)), some = asks.some((x) => x > 0);
      const group: TaskGroup = isOver(root) && !some ? "over" : n.error !== null ? "lost" : some ? "you" : root.at === "running" || root.at === "starting" ? "running" : "waiting";
      return { moved: Math.max(...rows.map((r) => r.t.moved_ms)) - n.skew, rows: rows.map((r, i): PlacedTask => ({ id: `${n.id}|${r.t.id}`, node: n.id, nodeName: n.name, lost: n.error !== null, skew: n.skew, t: r.t, depth: r.depth, group, asks: n.error !== null ? 0 : asks[i] })) };
    });
  });
  return trees.sort((a, b) => b.moved - a.moved).flatMap((x) => x.rows);
}

/** The strip's note: tasks that are not over (a part is not one), and how many answers they need. */
export function taskNote(nodes: TaskNode[]) {
  const all = placedTasks(nodes), asks = all.reduce((n, x) => n + x.asks, 0);
  return { count: all.filter((x) => x.depth === 0 && x.group !== "over").length, alarms: asks ? [{ kind: "input" as const, count: asks, text: wording.work.nAsking(asks) }] : [] };
}

/** What to tell the user of a new list, once each; a node heard for the first time tells nothing, one without contact changes nothing. */
export function taskNews(told: ReadonlyMap<string, ReadonlySet<string>>, nodes: TaskNode[]) {
  const next = new Map<string, ReadonlySet<string>>(), fresh: PlacedTask[] = [];
  for (const n of nodes) {
    const had = told.get(n.id);
    if (n.error !== null) { if (had) next.set(n.id, had); continue; }
    const now = placedTasks([n]).filter((x) => x.asks > 0), keys = (x: PlacedTask) => { const holds = holdsOf(n, x.t.id); return [...holds.filter((h) => h.state === "open").map((h) => `${x.id}|${h.id}`), ...(stuckOn(x.t, holds) ? [`${x.id}|${x.t.wait?.on ?? ""}`] : [])]; };
    if (had) fresh.push(...now.filter((x) => keys(x).some((k) => !had.has(k))));
    next.set(n.id, new Set(now.flatMap(keys)));
  }
  return { told: next, fresh };
}

/** Where a task stands, in one line: what it waits for and until when, or since when it is so. */
export function standsText(t: TaskShort, now: number, skew: number): string {
  const w = wording.work, ago = span(Math.max(0, now + skew - t.moved_ms));
  if (!t.wait || isOver(t)) return w.since(ago);
  return [t.wait.what || w.on[t.wait.on], t.wait.until_ms !== null && untilText(t.wait.until_ms, now, skew)].filter(Boolean).join(" · ");
}

/** Titles as the node's providers and identities have them. */
export interface Names { providers: Record<string, string>; accounts: Record<string, string> }
/** A provider, a model, an identity: by their names. An identity nobody named is said to be one, its id is no name. */
export const choiceText = (c: { provider: string; model?: string | null; account?: string | null }, names: Names): string =>
  [names.providers[c.provider] ?? c.provider, c.model, c.account && (names.accounts[c.account] ?? wording.work.someAccount)].filter(Boolean).join(" · ");

/** The steps by which a task changes hands after a break, and how far it is. `null`: nothing broke, or it is long over. */
export interface Recovery { why: string; from: Choice; to: Choice | null; step: "choosing" | "starting" | "going" }
export function recoveryOf(t: Task): Recovery | null {
  if (isOver(t)) return null;
  const last = t.switches[t.switches.length - 1], a = t.attempt;
  const now = a && { provider: a.provider, account: a.account ?? null, model: a.model ?? null };
  if (t.at === "interrupted" && now) return { why: t.wait?.what ?? "", from: now, to: null, step: "choosing" };
  if (!last) return null;
  if (t.at === "starting") return { why: last.why, from: last.from, to: last.to, step: "starting" };
  // It is told until the attempt that came of it is over.
  return a && a.ended_ms === undefined && a.since_ms >= last.at_ms ? { why: last.why, from: last.from, to: last.to, step: "going" } : null;
}

export const targetText = (t: EffectTarget | null): string => (!t ? "" : t.at === "ref" ? `${t.remote} ${t.name}` : t.at === "head" ? `${t.repo} ${t.branch}` : t.at === "number" ? `${t.repo}#${t.number}` : t.at === "package" ? `${t.name} ${t.version}` : t.name);
export const proofText = (p: Proof): string => (p.kind === "place" ? `${p.file}:${p.line}` : p.kind === "command" ? `${p.command}\n${p.output}` : p.path);
/** An end nobody saw: it is said to be so, or it began in an attempt that is over. What the attempt at work began may still end by itself. */
export const isOpenEffect = (e: Pick<Effect, "state" | "attempt">, t: Pick<Task, "at" | "attempt">) =>
  e.state === "unknown" || (e.state === "begun" && (isOver(t) || !t.attempt || t.attempt.ended_ms !== undefined || e.attempt.slice(e.attempt.lastIndexOf("/") + 1) !== `a${t.attempt.n}`));
/** Its class or the task it is a part of narrow what it may do, whatever its own rules say. */
export const isNarrowed = (t: Pick<TaskShort, "class" | "parent">) => t.class !== null || t.parent !== null;

const folder = (p: string) => p.replace(/\\/g, "/").replace(/\/+$/, "").replace(/^[A-Z]:/, (d) => d.toLowerCase());
/** The rules that hold in a folder, from the node down to the task's own; each can only narrow the one before. */
export function rulesAt(file: PolicyFile | null, cwd: string, own?: PolicyRules): { level: "node" | "project" | "task"; name: string; rules: PolicyRules }[] {
  const at = folder(cwd), within = (p: string) => { const f = folder(p); return at === f || at.startsWith(`${f}/`); };
  return [
    ...(file?.node ? [{ level: "node" as const, name: "", rules: file.node }] : []),
    ...Object.entries(file?.projects ?? {}).filter(([p]) => within(p)).sort((a, b) => a[0].length - b[0].length).map(([name, rules]) => ({ level: "project" as const, name, rules })),
    ...(own ? [{ level: "task" as const, name: "", rules: own }] : []),
  ];
}
/** One level in lines: what it says, and nothing about what it leaves open. An empty list allows none. */
export function ruleLines(r: PolicyRules, names: Names): [string, string][] {
  const w = wording.work.rules, list = (x: string[]) => (x.length ? x.join(", ") : w.none);
  const out: [string, string][] = [];
  if (r.providers) out.push([w.providers, list(r.providers.map((p) => names.providers[p] ?? p))]);
  if (r.accounts) out.push([w.accounts, list(r.accounts.map((a) => names.accounts[a] ?? wording.work.someAccount))]);
  if (r.models) out.push([w.models, list(r.models)]);
  if (r.nodes) out.push([w.nodes, list(r.nodes)]);
  if (r.tools) out.push([w.tools, list(r.tools)]);
  for (const [k, v] of Object.entries(r.effects ?? {})) out.push([w.effects[k] ?? k, w.words[v]]);
  if (r.push) out.push([w.push, list(r.push)]);
  if (r.network) out.push([w.network, w.words[r.network]]);
  if (r.data) out.push([w.data, r.data]);
  return out;
}

export type HoldBlock = "lost" | "gone" | "changed";
/** What stands between a question the user opened and an answer: an answer is for exactly what was read. */
export function holdBlock(seen: TaskHold, node: TaskNode | undefined): HoldBlock | null {
  if (!node) return "gone";
  if (node.error !== null) return "lost";
  const now = node.holds.find((h) => h.id === seen.id && h.subject.of === "task" && seen.subject.of === "task" && h.subject.task === seen.subject.task);
  return !now || (now.state !== "open" && now.state !== "later") ? "gone" : now.seq !== seen.seq ? "changed" : null;
}
