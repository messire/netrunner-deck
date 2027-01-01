/**
 * HARNESS › SYNC, the pure part: statuses and actions of a row, the plan
 * APPLY runs, the base both machines record afterwards, and a line diff
 * for the viewer. Rows come from `deck.harness.sync.compare` on the left
 * machine ("here"); the right machine is "there".
 */
import { activeLexicon, cached, live } from "./lexicon";
import { wordingFor } from "./lexicon/copy";

/** One object as both machines have it (deck-server's `Row`). */
export interface SyncRow {
  id: string;
  /** "" for the personal harness, else the repository key. */
  scope?: string;
  kind: string;
  name: string;
  description: string | null;
  here: string | null;
  there: string | null;
  base: string | null;
  here_mtime_ms: number;
  there_mtime_ms: number;
  status: SyncStatus;
  action: SyncAction;
}
export type SyncStatus = "same" | "here" | "there" | "conflict" | "newhere" | "newthere" | "delhere" | "delthere";
/** push: left → right · pull: right → left · delete_here: remove on the left · delete_there: on the right. */
export type SyncAction = "push" | "pull" | "delete_here" | "delete_there" | "none";

export interface SyncObj { id: string; scope?: string; kind: string; name: string; hash: string; mtime_ms: number; description?: string | null }
/** `clients`: the other AI clients installed on that machine (codex, copilot, gemini). */
export interface Manifest { machine: string; objects: SyncObj[]; clients?: string[] }
/** Wire form of an object's content: files (base64) or a JSON value; null when the machine has none. */
export type SyncContent = { files: Record<string, string> } | { json: unknown } | null;

export const STATUS: Record<SyncStatus, { label: string; color: string; fill?: boolean }> = {
  conflict: { label: "CONFLICT", color: "var(--status-sync-conflict)", fill: true },
  here: { label: "CHANGED HERE", color: "var(--status-sync-here)" },
  there: { label: "CHANGED THERE", color: "var(--status-sync-there)" },
  newhere: { label: "NEW HERE", color: "var(--status-sync-new)" },
  newthere: { label: "NEW THERE", color: "var(--status-sync-new)" },
  delhere: { label: "DELETED HERE", color: "var(--status-sync-deleted)" },
  delthere: { label: "DELETED THERE", color: "var(--status-sync-deleted)" },
  same: { label: "MATCH", color: "var(--status-sync-same)" },
};
export const STATUS_ORDER: SyncStatus[] = ["conflict", "here", "there", "newhere", "newthere", "delhere", "delthere", "same"];

export const KIND_ORDER = [
  "instructions", "setting", "mcp", "skill", "agent", "command", "rule", "hook",
  "codex-instructions", "codex-prompt", "codex-mcp",
  "copilot-instructions", "copilot-instruction", "copilot-agent", "copilot-skill", "copilot-mcp",
  "gemini-instructions", "gemini-command", "gemini-skill", "gemini-mcp", "agents-skill",
];
/** One set's kind titles, built once per set. */
const kindTitles = cached((id): Readonly<Record<string, string>> => {
  const { kinds } = wordingFor(id).loadout;
  return {
  instructions: kinds.instructions, setting: kinds.settings, mcp: kinds.mcp, skill: kinds.skills, agent: kinds.daemons, command: kinds.commands, rule: kinds.rules, hook: kinds.hooks,
  "codex-instructions": `CODEX · ${kinds.instructions}`, "codex-prompt": `CODEX · ${kinds.prompts}`, "codex-mcp": `CODEX · ${kinds.mcp}`,
  "copilot-instructions": `COPILOT · ${kinds.instructions}`, "copilot-instruction": `COPILOT · ${kinds.rules}`, "copilot-agent": `COPILOT · ${kinds.daemons}`, "copilot-skill": `COPILOT · ${kinds.skills}`, "copilot-mcp": `COPILOT · ${kinds.mcp}`,
  "gemini-instructions": `GEMINI · ${kinds.instructions}`, "gemini-command": `GEMINI · ${kinds.commands}`, "gemini-skill": `GEMINI · ${kinds.skills}`, "gemini-mcp": `GEMINI · ${kinds.mcp}`,
  "agents-skill": `~/.agents · ${kinds.skills}`,
  };
});
/** In the active lexicon: read on use, never kept. */
export const KIND_TITLE: Readonly<Record<string, string>> = live(() => kindTitles(activeLexicon()));
/** A kind's title in the active set; read it where it is shown, not into a kept group. */
export const kindTitle = (kind: string) => KIND_TITLE[kind] ?? kind.toUpperCase();

/**
 * Pure. The actions a row can take, its default first; labels use the two machines' names.
 * Two for every row (sync it, or skip it); a conflict has no default, so it offers both sides.
 * Deleting what nobody deleted is a CATALOGUE action: SYNC only carries a deletion one side already made.
 */
export function actionsOf(status: SyncStatus, left: string, right: string): { value: SyncAction; label: string }[] {
  const push = { value: "push" as const, label: `→ TO ${right}` };
  const pull = { value: "pull" as const, label: `← TO ${left}` };
  const skip = { value: "none" as const, label: "SKIP" };
  switch (status) {
    case "same": return [];
    case "here": case "newhere": return [push, skip];
    case "there": case "newthere": return [pull, skip];
    case "conflict": return [{ value: "none", label: "SKIP · PICK A SIDE" }, { ...push, label: `TAKE ${left} →` }, { ...pull, label: `← TAKE ${right}` }];
    case "delhere": return [{ value: "delete_there", label: `✕ DELETE ON ${right} TOO` }, skip];
    case "delthere": return [{ value: "delete_here", label: `✕ DELETE ON ${left} TOO` }, skip];
  }
}

/** A name in two parts: what it shares with its neighbour may be cut, what tells them apart stays. */
export interface NodeName { full: string; head: string; tail: string }

/** Pure. The two sides' names, told apart without the whole of them (#250). Equal names get what differs by nature: their ids. */
export function tellApart(a: { id: string; name: string }, b: { id: string; name: string }): [NodeName, NodeName] {
  const same = a.name.trim().toUpperCase() === b.name.trim().toUpperCase();
  const [x, y] = [a, b].map((m) => `${m.name.trim()}${same ? ` · ${m.id}` : ""}`.toUpperCase());
  let n = 0;
  while (n < x.length && n < y.length && x[n] === y[n]) n++;
  // Back to the start of the word that differs, but not so far that the difference is out of sight.
  let at = n;
  while (at > 0 && n - at < 8 && !/[\s\-_./@:·]/.test(x[at - 1])) at--;
  if (at < 4) at = 0;
  const cut = (s: string): NodeName => (at && at < s.length ? { full: s, head: s.slice(0, at), tail: s.slice(at) } : { full: s, head: "", tail: s });
  return [cut(x), cut(y)];
}
/** Pure. The name for a place too small for both parts. */
export const briefName = (n: NodeName) => (n.head.length > 4 ? `…${n.tail.replace(/^[\s\-_./@:·]+/, "")}` : n.full);

/** Pure. The action a double click switches a row to: the next one of `actionsOf`. */
export function nextAction(status: SyncStatus, current: SyncAction): SyncAction {
  const vals = actionsOf(status, "", "").map((o) => o.value);
  if (!vals.length) return current;
  return vals[(vals.indexOf(current) + 1) % vals.length];
}

/** Pure. SYNC ALL / SKIP ALL for a group: every row's default, or skip. Conflicts keep their pick (no side is a default). */
export function bulkPick(rows: SyncRow[], sync: boolean): Record<string, SyncAction> {
  const out: Record<string, SyncAction> = {};
  for (const r of rows) {
    if (r.status === "same" || r.status === "conflict") continue;
    out[r.id] = sync ? actionsOf(r.status, "", "")[0].value : "none";
  }
  return out;
}

/** Pure. What the machines remember of these picks: objects to leave out next time too, and objects no longer left out. */
export function skipChange(picks: Record<string, SyncAction>): { skip: string[]; unskip: string[] } {
  const ids = Object.keys(picks);
  return { skip: ids.filter((id) => picks[id] === "none"), unskip: ids.filter((id) => picks[id] !== "none") };
}

/** Where an object new on one machine already is on the other one, under another id. */
export interface Elsewhere { id: string; scope: string; name: string; same: boolean }

/**
 * Pure. For NEW rows: the object the other machine already has with the same
 * content (any name, any scope, repositories only it has included) or, failing
 * that, with the same kind and name in another scope. Such a row starts as SKIP.
 */
export function elsewhereOf(rows: SyncRow[], leftObjs: SyncObj[], rightObjs: SyncObj[]): Record<string, Elsewhere> {
  const index = (objs: SyncObj[]) => {
    const byHash = new Map<string, SyncObj>(), byName = new Map<string, SyncObj>();
    for (const o of objs) {
      if (!byHash.has(o.hash)) byHash.set(o.hash, o);
      const k = `${o.kind}/${o.name.toLowerCase()}`;
      if (!byName.has(k)) byName.set(k, o);
    }
    return { byHash, byName };
  };
  const L = index(leftObjs), R = index(rightObjs);
  const out: Record<string, Elsewhere> = {};
  for (const r of rows) {
    const other = r.status === "newhere" ? R : r.status === "newthere" ? L : null;
    const h = r.status === "newhere" ? r.here : r.there;
    if (!other || !h) continue;
    const same = other.byHash.get(h);
    const o = same && same.id !== r.id ? same : other.byName.get(`${r.kind}/${r.name.toLowerCase()}`);
    if (o && o.id !== r.id) out[r.id] = { id: o.id, scope: o.scope ?? "", name: o.name, same: o.hash === h };
  }
  return out;
}

/** Pure. The action a row runs: the person's pick, else the server's default. */
export const actionOf = (r: SyncRow, picked: Record<string, SyncAction>): SyncAction => picked[r.id] ?? r.action;

export interface SyncPlan {
  push: string[];
  pull: string[];
  deleteHere: string[];
  deleteThere: string[];
}

/** Pure. What APPLY does, by direction. */
export function planOf(rows: SyncRow[], picked: Record<string, SyncAction>): SyncPlan {
  const p: SyncPlan = { push: [], pull: [], deleteHere: [], deleteThere: [] };
  for (const r of rows) {
    if (r.status === "same") continue;
    const a = actionOf(r, picked);
    if (a === "push" && r.here) p.push.push(r.id);
    else if (a === "pull" && r.there) p.pull.push(r.id);
    else if (a === "delete_here") p.deleteHere.push(r.id);
    else if (a === "delete_there") p.deleteThere.push(r.id);
  }
  return p;
}

export const planSize = (p: SyncPlan) => p.push.length + p.pull.length + p.deleteHere.length + p.deleteThere.length;

/** What a machine had at the comparison, by object: a hash, or null for nothing. */
export type Expected = Record<string, string | null>;

/** Pure. For each direction of the plan, what its receiving machine had: `sync.put` writes nothing when that is no longer so. */
export function expectedOf(rows: SyncRow[], plan: SyncPlan): Record<keyof SyncPlan, Expected> {
  const by = new Map(rows.map((r) => [r.id, r]));
  const had = (ids: string[], side: "here" | "there"): Expected => Object.fromEntries(ids.map((id) => [id, by.get(id)?.[side] ?? null]));
  return { push: had(plan.push, "there"), pull: had(plan.pull, "here"), deleteHere: had(plan.deleteHere, "here"), deleteThere: had(plan.deleteThere, "there") };
}

/** Pure. Did `sync.put` refuse because its machine is no longer as it was compared? (deck-server's words) */
export const comparedBefore = (e: unknown) => String(e).includes("changed since the comparison");

/**
 * Pure. The base both machines keep after APPLY: every object that now
 * matches gets its hash, every object gone from both is forgotten.
 * `written` is the hash each machine reported for what it was given.
 */
export function baseAfter(rows: SyncRow[], plan: SyncPlan, written: Record<string, string>): Record<string, string | null> {
  const out: Record<string, string | null> = {};
  for (const r of rows) if (r.status === "same" && r.here) out[r.id] = r.here;
  for (const id of plan.push) out[id] = written[id] ?? rows.find((r) => r.id === id)?.here ?? null;
  for (const id of plan.pull) out[id] = written[id] ?? rows.find((r) => r.id === id)?.there ?? null;
  // A delete is only offered where the other side has none: gone from both.
  for (const id of [...plan.deleteHere, ...plan.deleteThere]) out[id] = null;
  return out;
}

/** Pure. Count of rows per status. */
export function countByStatus(rows: SyncRow[]): Partial<Record<SyncStatus, number>> {
  const n: Partial<Record<SyncStatus, number>> = {};
  for (const r of rows) n[r.status] = (n[r.status] ?? 0) + 1;
  return n;
}

/**
 * Pure. Rows grouped by kind in a fixed order; inside a kind, problems first, then by name.
 * No title in the groups: a lexicon switch must not make new groups (`kindTitle` where shown).
 */
export function groupRows(rows: SyncRow[]): { kind: string; rows: SyncRow[] }[] {
  const by = new Map<string, SyncRow[]>();
  for (const r of rows) (by.get(r.kind) ?? by.set(r.kind, []).get(r.kind)!).push(r);
  const rank = (s: SyncStatus) => STATUS_ORDER.indexOf(s);
  return [...by.keys()]
    .sort((a, b) => (KIND_ORDER.indexOf(a) + 99) % 99 - (KIND_ORDER.indexOf(b) + 99) % 99 || a.localeCompare(b))
    .map((k) => ({
      kind: k,
      rows: [...by.get(k)!].sort((a, b) => rank(a.status) - rank(b.status) || a.name.toLowerCase().localeCompare(b.name.toLowerCase())),
    }));
}

/** Pure. Rows matching a status filter and a search text (name, kind, description). */
export function filterRows(rows: SyncRow[], status: SyncStatus | null, query: string): SyncRow[] {
  const q = query.trim().toLowerCase();
  return rows.filter((r) => (!status || r.status === status) && (!q || `${r.name} ${r.kind} ${r.description ?? ""}`.toLowerCase().includes(q)));
}

const decode = (b64: string): string => {
  try {
    const bin = atob(b64);
    const bytes = Uint8Array.from(bin, (c) => c.charCodeAt(0));
    return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
  } catch {
    return "(binary file)";
  }
};

/** Pure. An object's content as named texts: one per file, or the pretty JSON. */
export function textsOf(c: SyncContent | undefined): Record<string, string> {
  if (!c) return {};
  if ("json" in c) return { json: JSON.stringify(c.json, null, 2) };
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(c.files)) out[k] = decode(v).replace(/\r\n/g, "\n");
  return out;
}

export type DiffLine = { t: "same" | "add" | "del"; s: string };

/** The same difference with other words: `a` and `b` line for line as they may be shown (#251). A line that differs only in what is hidden still differs. */
export function relined(lines: DiffLine[], a: string, b: string): DiffLine[] {
  const x = a === "" ? [] : a.split("\n"), y = b === "" ? [] : b.split("\n");
  let i = 0, j = 0;
  return lines.map((l) => { const s = l.t === "del" ? x[i] : y[j]; if (l.t !== "add") i++; if (l.t !== "del") j++; return { t: l.t, s: s ?? "" }; });
}

/** Pure. Line diff of `a` → `b` (LCS; long files fall back to whole-block replace). */
export function diffLines(a: string, b: string): DiffLine[] {
  const x = a === "" ? [] : a.split("\n");
  const y = b === "" ? [] : b.split("\n");
  if (x.length * y.length > 4_000_000) return [...x.map((s) => ({ t: "del" as const, s })), ...y.map((s) => ({ t: "add" as const, s }))];
  const n = x.length, m = y.length;
  const L: Uint32Array[] = Array.from({ length: n + 1 }, () => new Uint32Array(m + 1));
  for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) L[i][j] = x[i] === y[j] ? L[i + 1][j + 1] + 1 : Math.max(L[i + 1][j], L[i][j + 1]);
  const out: DiffLine[] = [];
  let i = 0, j = 0;
  while (i < n && j < m) {
    if (x[i] === y[j]) { out.push({ t: "same", s: x[i] }); i++; j++; }
    else if (L[i + 1][j] >= L[i][j + 1]) out.push({ t: "del", s: x[i++] });
    else out.push({ t: "add", s: y[j++] });
  }
  while (i < n) out.push({ t: "del", s: x[i++] });
  while (j < m) out.push({ t: "add", s: y[j++] });
  return out;
}

/** Pure. A diff with long unchanged runs folded to `context` lines around changes. */
export function foldDiff(lines: DiffLine[], context = 3): (DiffLine | { t: "fold"; n: number })[] {
  const keep = lines.map(() => false);
  lines.forEach((l, i) => { if (l.t !== "same") for (let k = Math.max(0, i - context); k <= Math.min(lines.length - 1, i + context); k++) keep[k] = true; });
  const out: (DiffLine | { t: "fold"; n: number })[] = [];
  let skipped = 0;
  lines.forEach((l, i) => {
    if (keep[i]) { if (skipped) out.push({ t: "fold", n: skipped }); skipped = 0; out.push(l); }
    else skipped++;
  });
  if (skipped) out.push({ t: "fold", n: skipped });
  return out;
}

// ---- repositories ------------------------------------------------------------------------

/** A repository as one machine has it (Deck's archive). */
export interface RepoRef { key: string; name: string; root: string }
export interface SharedRepo { key: string; name: string; left: string; right: string }

/** Keys deck-server accepts (letters, digits, `.`, `_`, `-`). */
const validKey = (k: string) => /^[A-Za-z0-9._-]+$/.test(k) && k !== "." && k !== "..";

/** Pure. Repositories both machines have (by key: the name, wherever each keeps it), and the rest. */
export function pairRepos(left: RepoRef[], right: RepoRef[]): { shared: SharedRepo[]; onlyLeft: RepoRef[]; onlyRight: RepoRef[] } {
  const l = left.filter((r) => validKey(r.key));
  const r = right.filter((x) => validKey(x.key));
  const rk = new Map(r.map((x) => [x.key, x]));
  const lk = new Set(l.map((x) => x.key));
  const shared = l.filter((x) => rk.has(x.key)).map((x) => ({ key: x.key, name: x.name, left: x.root, right: rk.get(x.key)!.root }));
  shared.sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
  return { shared, onlyLeft: l.filter((x) => !rk.has(x.key)), onlyRight: r.filter((x) => !lk.has(x.key)) };
}

/** Pure. Rows split by harness: personal first, then each repository in the given order. */
export function scopeRows(rows: SyncRow[], repos: { key: string; name: string }[]): { scope: string; title: string; rows: SyncRow[] }[] {
  const out = [{ scope: "", title: "Personal", rows: rows.filter((r) => !r.scope) }];
  for (const repo of repos) out.push({ scope: repo.key, title: repo.name, rows: rows.filter((r) => r.scope === repo.key) });
  return out;
}

// ---- other clients ---------------------------------------------------------------------------

export const CLIENTS = [
  { id: "claude", letter: "C", name: "Claude Code" },
  { id: "codex", letter: "X", name: "Codex" },
  { id: "copilot", letter: "P", name: "Copilot CLI" },
  { id: "gemini", letter: "G", name: "Gemini CLI" },
] as const;

/**
 * Pure. Where each client takes an object from (deck-server's
 * `harness_render` makes the personal copies), or null when it cannot use it.
 */
export function clientUse(scope: string, kind: string, name: string): Record<string, string | null> {
  const personal: Record<string, [string | null, string | null, string | null]> = {
    instructions: ["~/.codex/AGENTS.md", "~/.copilot/copilot-instructions.md", "~/.gemini/GEMINI.md"],
    skill: ["~/.agents/skills", "~/.agents/skills", "~/.agents/skills"],
    agent: [null, "~/.copilot/agents/*.agent.md", null],
    command: ["~/.codex/prompts", null, "~/.gemini/commands/*.toml"],
    rule: [null, "~/.copilot/instructions", null],
    mcp: ["~/.codex/config.toml", "~/.copilot/mcp-config.json", "~/.gemini/settings.json"],
  };
  const repo: Record<string, [string | null, string | null, string | null]> = {
    instructions: name === "CLAUDE.md" ? ["reads CLAUDE.md", "reads CLAUDE.md", "reads CLAUDE.md"] : [null, "reads .claude/CLAUDE.md", null],
    skill: [null, "reads .claude/skills", null],
    mcp: [null, "reads .mcp.json", null],
  };
  // The other clients' own harness: only that client uses it, as it is.
  const own = /^(codex|copilot|gemini)-/.exec(kind)?.[1];
  if (own) return { claude: null, codex: null, copilot: null, gemini: null, [own]: "its own file" };
  if (kind === "agents-skill") return { claude: null, codex: "~/.agents/skills", copilot: "~/.agents/skills", gemini: "~/.agents/skills" };
  const [x, p, g] = (scope ? repo : personal)[kind] ?? [null, null, null];
  return { claude: "source", codex: x, copilot: p, gemini: g };
}
