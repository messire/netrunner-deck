import type { Agent, AgentStatus, Pane, Role, Tab, Tree, Workspace } from "./api";
import { SEP, serverOf } from "./servers";

/**
 * Sidebar tree model: repo › space (workspace) › tab › session (pane).
 *
 * Herdr's own aggregates (`agent_status` on tab/workspace) are kept as the
 * truth for those levels; only the repo level is rolled up here. A tab with a
 * single pane collapses into one session row; a split tab keeps the tab row
 * and lists its sessions one level deeper. Pure functions, covered by
 * `tree.test.ts`.
 *
 * Orchestrators (docs/adr/0011-orchestrators.md): on a deck-server that says
 * who is MAIN and who started whom (`Tree.roles`), a session that another
 * one started (a worker) is shown under that session, not at its own place,
 * and the sessions flagged MAIN leave the tree for a group of their own at
 * the top of their server (`buildForest`). A server that says nothing keeps
 * the plain tree.
 *
 * A node's `status` is read from its tree item each time: a status that
 * changes in place (liveTree.ts) needs no new forest.
 */

export interface SessionNode {
  kind: "session";
  id: string;
  pane: Pane;
  agent: Agent | null;
  status: AgentStatus;
  /** Agent kind (`claude`, `codex`) or null for a plain shell. */
  agentKind: string | null;
  /** Its own name; `row` is the one its row shows (`labelOf`). */
  label: string;
  row: string;
  /** Its tab's only pane. */
  solo: boolean;
  /** Flagged MAIN on its server; `null` when the server does not know orchestrators (no action for it). */
  main: boolean | null;
  /** The session that started this one, when that one is still there. */
  owner: string | null;
  /** The sessions this one started, shown under it. */
  workers: SessionNode[];
}
export interface TabNode {
  kind: "tab";
  id: string;
  tab: Tab;
  status: AgentStatus;
  sessions: SessionNode[];
  /** Set when the tab holds exactly one pane: the row is that session. */
  single: SessionNode | null;
}
export interface SpaceNode {
  kind: "space";
  id: string;
  workspace: Workspace;
  status: AgentStatus;
  /** Primary checkout of its repo (`worktree` present, not a linked worktree). */
  root: boolean;
  linked: boolean;
  tabs: TabNode[];
  agents: number;
}
export interface RepoNode {
  kind: "repo";
  id: string;
  label: string;
  status: AgentStatus;
  spaces: SpaceNode[];
  agents: number;
}
export type RootNode = RepoNode | SpaceNode;

/** Lower = more urgent. `unknown` (shell, no agent) sorts last. */
export const RANK: Record<AgentStatus, number> = { blocked: 0, working: 1, idle: 2, done: 3, unknown: 4 };

export const rollup = (statuses: AgentStatus[]): AgentStatus =>
  statuses.reduce<AgentStatus>((acc, s) => ((RANK[s] ?? 9) < (RANK[acc] ?? 9) ? s : acc), "unknown");

export const sessionLabel = (pane: Pane, agent: Agent | null): string =>
  pane.label || agent?.name || agent?.display_agent || agent?.agent || pane.display_agent || pane.agent || pane.title || "shell";

/** The Claude session in a pane, when its server detected one. */
export const sessionOf = (p: Pane): string | null => (p.agent_session?.kind === "id" && p.agent_session.value ? p.agent_session.value : null);

/** What a tree is asked by id. It belongs to one snapshot: a new tree gets a new index. */
export interface TreeIndex {
  panes: ReadonlyMap<string, Pane>;
  /** The first pane of each Claude session. */
  sessions: ReadonlyMap<string, Pane>;
  tabs: ReadonlyMap<string, Tab>;
  agents: ReadonlyMap<string, Agent>;
  /** Panes in each tab. */
  perTab: ReadonlyMap<string, number>;
}

/** Built in one pass; of two records with one id the first counts. */
export function indexTree(t: Tree | undefined): TreeIndex {
  const first = <T>(xs: readonly T[] = [], id: (x: T) => string | null): Map<string, T> => {
    const out = new Map<string, T>();
    for (const x of xs) { const k = id(x); if (k !== null && !out.has(k)) out.set(k, x); }
    return out;
  };
  const perTab = new Map<string, number>();
  for (const p of t?.panes ?? []) perTab.set(p.tab_id, (perTab.get(p.tab_id) ?? 0) + 1);
  return { panes: first(t?.panes, (p) => p.pane_id), sessions: first(t?.panes, sessionOf), tabs: first(t?.tabs, (x) => x.tab_id), agents: first(t?.agents, (a) => a.pane_id), perTab };
}

/** The name a pane goes by everywhere: its tab's when it is the tab's only pane, else its own. */
export function labelOf(ix: TreeIndex, pane: Pane): string {
  const tab = ix.perTab.get(pane.tab_id) === 1 ? ix.tabs.get(pane.tab_id) : undefined;
  return tab ? tab.label : sessionLabel(pane, ix.agents.get(pane.pane_id) ?? null);
}

/** The tree, and the MAIN sessions taken out of it (each with its workers). */
export interface Forest { roots: RootNode[]; mains: SessionNode[] }

/** A session and every session under it (its workers, theirs, ...). */
export const branch = (s: SessionNode): SessionNode[] => [s, ...s.workers.flatMap(branch)];

/** The most urgent status among the sessions under `s` (not its own). */
export const workersStatus = (s: SessionNode): AgentStatus => rollup(s.workers.flatMap(branch).map((w) => w.status));

/** Worker → the session it is shown under, for every nested session of the forest. */
export function ownersOf(f: Forest): Map<string, string> {
  const out = new Map<string, string>();
  const walk = (s: SessionNode) => { for (const w of s.workers) { out.set(w.id, s.id); walk(w); } };
  f.mains.forEach(walk);
  for (const sp of spaces(f.roots)) for (const tb of sp.tabs) tb.sessions.forEach(walk);
  return out;
}

/** The session at the top of a worker's chain (itself when nobody started it). */
export function leadOf(owners: ReadonlyMap<string, string>, pane: string): string {
  let at = pane;
  for (let n = 0; n < 64; n++) { const up = owners.get(at); if (!up) break; at = up; }
  return at;
}

/** Every session under `pane` (its workers, theirs, ...), in tree order. */
export function crewOf(sessions: ReadonlyMap<string, SessionNode>, pane: string): SessionNode[] {
  const top = sessions.get(pane);
  return top ? branch(top).slice(1) : [];
}
/** Every session of the forest by its id. */
export const sessionsOf = (f: Forest): Map<string, SessionNode> =>
  new Map([...f.mains, ...spaces(f.roots).flatMap((sp) => sp.tabs.flatMap((tb) => tb.sessions))].flatMap(branch).map((s) => [s.id, s]));

export const buildTree = (t: Tree | undefined): RootNode[] => buildForest(t).roots;

/**
 * `nest: false` (RUNS › REPOSITORIES, #50): every session at its own place,
 * MAIN ones too; the roles still say which is MAIN.
 */
export function buildForest(t: Tree | undefined, opts: { nest?: boolean } = {}): Forest {
  const nest = opts.nest !== false;
  if (!t) return { roots: [], mains: [] };
  const ix = indexTree(t);
  const roleByPane = new Map<string, Role>((t.roles ?? []).map((r) => [r.pane_id, r] as const));
  const nodes = new Map<string, SessionNode>();
  for (const pane of t.panes) {
    const agent = ix.agents.get(pane.pane_id) ?? null;
    const role = roleByPane.get(pane.pane_id);
    nodes.set(pane.pane_id, {
      kind: "session",
      id: pane.pane_id,
      pane,
      agent,
      get status() { return agent?.agent_status ?? (pane.agent ? pane.agent_status : "unknown"); },
      agentKind: agent?.display_agent ?? agent?.agent ?? pane.display_agent ?? pane.agent ?? null,
      label: sessionLabel(pane, agent),
      row: labelOf(ix, pane),
      solo: ix.perTab.get(pane.tab_id) === 1,
      main: role ? role.main : null,
      owner: null,
      workers: [],
    });
  }
  // Who is under whom: a worker whose owner is still there (and is not its
  // own ancestor: a broken chain stays flat rather than vanishing).
  const under = (id: string, ancestor: string): boolean => {
    for (let at = roleByPane.get(id)?.started_by, n = 0; at && n < 64; at = roleByPane.get(at)?.started_by, n++) if (at === ancestor) return true;
    return false;
  };
  for (const node of nodes.values()) {
    if (!nest) break;
    const by = roleByPane.get(node.id)?.started_by;
    const owner = by && by !== node.id ? nodes.get(by) : undefined;
    // A MAIN is shown in the group at the top, whoever started it.
    if (!owner || node.main || under(owner.id, node.id)) continue;
    node.owner = owner.id;
    owner.workers.push(node);
  }
  const placed = (s: SessionNode) => !s.owner && (!s.main || !nest);
  const session = (pane: Pane): SessionNode => nodes.get(pane.pane_id)!;
  const grouped = <T>(xs: readonly T[], by: (x: T) => string): Map<string, T[]> => {
    const out = new Map<string, T[]>();
    for (const x of xs) { const k = by(x), had = out.get(k); if (had) had.push(x); else out.set(k, [x]); }
    return out;
  };
  const inTab = grouped(t.panes, (p) => p.tab_id), inSpace = grouped(t.tabs, (x) => x.workspace_id);
  const tabNode = (tab: Tab): TabNode => {
    const sessions = (inTab.get(tab.tab_id) ?? []).map(session).filter(placed);
    return { kind: "tab", id: tab.tab_id, tab, get status() { return tab.agent_status; }, sessions, single: sessions.length === 1 && sessions[0].solo ? sessions[0] : null };
  };
  const spaceNode = (w: Workspace): SpaceNode => {
    // A tab whose sessions are all shown elsewhere (workers, MAIN) is not listed.
    const tabs = (inSpace.get(w.workspace_id) ?? []).map(tabNode).filter((tb) => tb.sessions.length > 0);
    const agents = tabs.reduce((n, tb) => n + tb.sessions.filter((s) => s.agent).length, 0);
    const linked = w.worktree?.is_linked_worktree === true;
    return { kind: "space", id: w.workspace_id, workspace: w, get status() { return w.agent_status; }, root: !!w.worktree && !linked, linked, tabs, agents };
  };

  const roots: RootNode[] = [];
  const repos = new Map<string, RepoNode>();
  for (const w of t.workspaces) {
    const node = spaceNode(w);
    if (!w.worktree) { roots.push(node); continue; }
    // Repos of different servers stay apart (ids are `<server>|<id>`, see servers.ts).
    const server = serverOf(w.workspace_id);
    const key = server ? `${server}${SEP}${w.worktree.repo_key}` : w.worktree.repo_key;
    let repo = repos.get(key);
    if (!repo) {
      const list: SpaceNode[] = [];
      repo = { kind: "repo", id: `repo:${key}`, label: w.worktree.repo_name, get status() { return rollup(list.map((s) => s.status)); }, spaces: list, agents: 0 };
      repos.set(key, repo);
      roots.push(repo);
    }
    repo.spaces.push(node);
  }
  for (const r of repos.values()) r.agents = r.spaces.reduce((n, s) => n + s.agents, 0);
  const mains = nest ? t.panes.map(session).filter((s) => s.main) : [];
  return { roots, mains };
}

export const spaces = (roots: RootNode[]): SpaceNode[] => roots.flatMap((r) => (r.kind === "repo" ? r.spaces : [r]));

/** Does this node (at any depth) contain the pane? */
export function contains(node: RootNode | TabNode | SessionNode, paneId: string | null): boolean {
  if (!paneId) return false;
  if (node.kind === "session") return branch(node).some((s) => s.id === paneId);
  if (node.kind === "tab") return node.sessions.some((s) => contains(s, paneId));
  if (node.kind === "space") return node.tabs.some((tb) => contains(tb, paneId));
  return node.spaces.some((s) => contains(s, paneId));
}

/** Holds a session that is working or waiting for an answer. */
export function isActive(node: RootNode | TabNode | SessionNode): boolean {
  if (node.kind === "session") return branch(node).some((s) => s.status === "working" || s.status === "blocked");
  return (node.kind === "repo" ? node.spaces : node.kind === "space" ? node.tabs : node.sessions).some(isActive);
}

/** First pane to show for a node: the focused one, else the first. */
export function firstPane(node: RootNode | TabNode): Pane | null {
  const panes: Pane[] =
    node.kind === "tab" ? node.sessions.map((s) => s.pane)
    : node.kind === "space" ? node.tabs.flatMap((tb) => tb.sessions.map((s) => s.pane))
    : node.spaces.flatMap((s) => s.tabs.flatMap((tb) => tb.sessions.map((x) => x.pane)));
  return panes.find((p) => p.focused) ?? panes[0] ?? null;
}

export interface Waiting { session: SessionNode; path: string }

/**
 * Blocked sessions with their `repo / space / tab` path, in tree order: the
 * MAIN group first (`mains`), and a worker after the session it is under,
 * with that session's path in front.
 */
export function waiting(roots: RootNode[], mains: SessionNode[] = []): Waiting[] {
  const out: Waiting[] = [];
  const add = (s: SessionNode, path: string) => {
    if (s.status === "blocked") out.push({ session: s, path });
    for (const w of s.workers) add(w, [path, w.row].filter(Boolean).join(" / "));
  };
  for (const m of mains) add(m, m.row);
  const walk = (space: SpaceNode, repo?: RepoNode) => {
    for (const tb of space.tabs) {
      for (const s of tb.sessions) {
        // Repeated names collapse: a root checkout named like its repo, a tab named like its space.
        const parts = [repo?.label];
        if (space.workspace.label !== repo?.label) parts.push(space.workspace.label);
        if (!tb.single || tb.tab.label !== space.workspace.label) parts.push(tb.tab.label);
        if (!tb.single) parts.push(s.label);
        add(s, parts.filter(Boolean).join(" / "));
      }
    }
  };
  for (const r of roots) r.kind === "repo" ? r.spaces.forEach((s) => walk(s, r)) : walk(r);
  return out;
}

export const ctxPct = (tokens?: Record<string, string>): number | null => {
  const n = parseInt(tokens?.ctx ?? "", 10);
  return Number.isFinite(n) ? n : null;
};

/** What SESSIONS shows: nothing, only active sessions, or everything; its button cycles them. */
export const TREE_MODES = ["closed", "active", "all"] as const;
export type TreeMode = (typeof TREE_MODES)[number];
export const nextMode = (m: TreeMode): TreeMode => TREE_MODES[(TREE_MODES.indexOf(m) + 1) % TREE_MODES.length];
export const MODE_KEY = "deck.tree.mode";
export function loadMode(storage: Pick<Storage, "getItem"> | undefined): TreeMode {
  try {
    const v = storage?.getItem(MODE_KEY);
    return TREE_MODES.find((m) => m === v) ?? "all";
  } catch { return "all"; }
}
export function saveMode(storage: Pick<Storage, "setItem"> | undefined, mode: TreeMode): void {
  try { storage?.setItem(MODE_KEY, mode); } catch { /* private mode etc. */ }
}

/** Per repository / worktree: the same three-state toggle as SESSIONS, by node id (`deck.tree.nodeMode`). */
export const NODE_MODE_KEY = "deck.tree.nodeMode";
export function loadNodeModes(storage: Pick<Storage, "getItem"> | undefined): Record<string, TreeMode> {
  try {
    const v = JSON.parse(storage?.getItem(NODE_MODE_KEY) ?? "{}");
    if (!v || typeof v !== "object" || Array.isArray(v)) return {};
    return Object.fromEntries(Object.entries(v).filter(([, m]) => TREE_MODES.includes(m as TreeMode))) as Record<string, TreeMode>;
  } catch { return {}; }
}
export function saveNodeModes(storage: Pick<Storage, "setItem"> | undefined, modes: Record<string, TreeMode>): void {
  try { storage?.setItem(NODE_MODE_KEY, JSON.stringify(modes)); } catch { /* storage unavailable */ }
}

/** Per-node open/closed overrides, kept in localStorage (`deck.tree.open`). */
export const OPEN_KEY = "deck.tree.open";
export function loadOpen(storage: Pick<Storage, "getItem"> | undefined): Record<string, boolean> {
  try {
    const raw = storage?.getItem(OPEN_KEY);
    const v = raw ? JSON.parse(raw) : {};
    return v && typeof v === "object" ? v : {};
  } catch { return {}; }
}
export function saveOpen(storage: Pick<Storage, "setItem"> | undefined, open: Record<string, boolean>): void {
  try { storage?.setItem(OPEN_KEY, JSON.stringify(open)); } catch { /* private mode etc. */ }
}

/** Server sections folded in SESSIONS, by server id (`deck.srv.folded`), kept across restarts. */
export const FOLDED_KEY = "deck.srv.folded";
export function loadFolded(storage: Pick<Storage, "getItem"> | undefined): Record<string, boolean> {
  try {
    const v = JSON.parse(storage?.getItem(FOLDED_KEY) ?? "{}");
    return v && typeof v === "object" && !Array.isArray(v) ? v : {};
  } catch { return {}; }
}
/** Flips one server's fold and stores the result; the new map. */
export function toggleFolded(storage: Pick<Storage, "setItem"> | undefined, folded: Record<string, boolean>, id: string): Record<string, boolean> {
  const next = { ...folded };
  if (next[id]) delete next[id]; else next[id] = true;
  try { storage?.setItem(FOLDED_KEY, JSON.stringify(next)); } catch { /* storage unavailable */ }
  return next;
}
