/**
 * What Deck knows of one server's chats and tree (docs/adr/0017-node-sync.md):
 * the state its Rust side hands over whole (`node_state`) and then in changes
 * (`deck://node`), numbered per server. Pure; `nodeStore.ts` keeps it.
 *
 * Ids come as the server has them; here they get the server's tag (servers.ts).
 */
import type { Agent, Pane, Role, Tab, Tree, Workspace } from "./api";
import { tagDeep, tagId } from "./servers";

/** `none`: not a deck-server; `older`: a deck-server from before the node stream. Both have no tree here: it is polled. */
export type NodeStage = "stale" | "syncing" | "live" | "older" | "none" | "offline";

export interface NodeStatus {
  state: NodeStage;
  error: string | null;
  /** When what is shown was true (ms); null while it is. */
  as_of_ms: number | null;
  epoch: string | null;
  /** What an older server does not tell. */
  missing: string[];
}

export interface AskRecord {
  request_id: string;
  tool?: string | null;
  title?: string | null;
  description?: string;
  suggestions?: unknown[];
  tool_use_id?: string;
  input?: unknown;
  more?: boolean;
  answerable: boolean;
}

export interface AgentRecord {
  pane_id: string;
  /** Its server is back, its host is not yet. */
  away: boolean;
  session: string | null;
  connected: boolean;
  status: "idle" | "working" | "blocked";
  model: string | null;
  mode: string | null;
  host: { state: "running" | "exited" | ""; detail: string | null } | null;
  main: boolean;
  started_by: string | null;
  started_by_bot?: unknown;
  failed: boolean;
  asks: AskRecord[];
  notes: { kind: string; text: string }[];
  dirs: { commands: string | null; models: string | null } | null;
  auth?: { id: string } | null;
  last_reply?: { id: string; at: number };
  failed_turn?: { id: string };
}

export interface News { pane_id: string; session: string; what: "reply" | "failed" | "ask"; id: string; at?: number; main: boolean; started_by: string | null; started_by_bot?: unknown; /** Answers since the last one the user was told of, this one too; not there: one, or not known (yet). */ count?: number }
export type Told = Pick<News, "session" | "what" | "id" | "at">;

type Lists = { workspaces: Workspace[]; tabs: Tab[]; panes: Pane[]; agents: Agent[] };
type Whole = Lists & { roles: Role[] };
/** The items that are new or changed, the ids of those that are gone; `placed`: the order may be another. */
export type TreePatch = Partial<Whole> & { removed?: { [K in keyof Whole]?: string[] }; placed?: boolean };

/** `node_state`: all of it. */
export interface NodeWhole { server: string; n: number; status: NodeStatus; tree: Tree | null; agents: Record<string, AgentRecord>; news: News[]; opened?: string[] }
/** `deck://node`: what changed; a field that is not there did not. */
export interface NodeEvent {
  server: string; n: number; status: NodeStatus;
  tree?: Tree | null; patch?: TreePatch; agents?: Record<string, AgentRecord | null>; news?: News[];
  /** Panes opened while the server was live: only these are new chats. */
  opened?: string[];
}

export interface NodeView {
  server: string;
  n: number;
  status: NodeStatus;
  /** With tagged ids. */
  tree: Tree | null;
  /** By tagged pane id; the records themselves are as they came. (A live keep changes the map in place.) */
  agents: ReadonlyMap<string, AgentRecord>;
  news: readonly News[];
}

/** Everywhere it is shown a headless chat's agent (`deck-claude`) is just Claude. */
const named = <T extends { agent?: string | null; display_agent?: string | null }>(xs: T[]): T[] =>
  xs.map((x) => (x.agent === "deck-claude" ? { ...x, display_agent: "Claude" } : x));

/** Pure. A server's own tree with tagged ids and the agent's name as it is shown. */
export function tagTree(server: string, t: Tree): Tree {
  const x = tagDeep(server, t);
  const out: Tree = { ...x, panes: named(x.panes), agents: named(x.agents) };
  if (t.orchestra === true) out.orchestras = [server];
  return out;
}

const agentsOf = (server: string, agents: Record<string, AgentRecord | null>) =>
  Object.entries(agents).map(([pane, r]) => [tagId(server, pane), r] as const);

/** How a node's tree and records are kept from one state to the next. */
export interface Keep {
  /** A whole tree, its ids tagged. */
  whole: (t: Tree) => Tree;
  patch: (was: Tree, p: TaggedPatch) => Tree;
  agents: (was: ReadonlyMap<string, AgentRecord>, changed: (readonly [string, AgentRecord | null])[]) => ReadonlyMap<string, AgentRecord>;
}

/** Every state apart from the one before (liveTree.ts keeps them otherwise). */
const plain: Keep = {
  whole: (t) => t,
  patch: patchTree,
  agents: (was, changed) => {
    const next = new Map(was);
    for (const [pane, r] of changed) if (r) next.set(pane, r); else next.delete(pane);
    return next;
  },
};

export function wholeNode(w: NodeWhole, keep: Keep = plain): NodeView {
  return {
    server: w.server, n: w.n, status: w.status, tree: w.tree && keep.whole(tagTree(w.server, w.tree)),
    agents: new Map(agentsOf(w.server, w.agents) as [string, AgentRecord][]), news: w.news,
  };
}

/** `old` without `gone` and with `changed`: in the places of theirs, the new ones last. The same list when neither is there. */
function merged<T>(old: T[], changed: T[] | undefined, gone: string[] | undefined, id: (x: T) => string): T[] {
  if (!changed?.length && !gone?.length) return old;
  const now = new Map(changed?.map((x) => [id(x), x])), without = new Set(gone);
  const out: T[] = [];
  for (const x of old) {
    const key = id(x), next = now.get(key);
    now.delete(key);
    if (next) out.push(next); else if (!without.has(key)) out.push(x);
  }
  out.push(...now.values());
  return out;
}

/** In the order of a server's own lists: by the parent's place, then the item's own, then its id. */
function ordered<T>(items: T[], parent: (x: T) => number | undefined, at: (x: T) => number | undefined, id: (x: T) => string): T[] {
  const keyed = items.map((x) => ({ x, p: parent(x) ?? Infinity, n: at(x) ?? 0, id: id(x) }));
  keyed.sort((a, b) => (a.p === b.p ? 0 : a.p - b.p) || a.n - b.n || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
  return keyed.map((k) => k.x);
}
const placesOf = <T>(items: T[], id: (x: T) => string) => new Map(items.map((x, i) => [id(x), i]));
/** The place of a tab or pane in its parent, as a node's items carry it. */
const pos = (x: object) => (x as { pos?: number }).pos;

const workspaceId = (w: Workspace) => w.workspace_id, tabId = (b: Tab) => b.tab_id, paneId = (b: { pane_id: string }) => b.pane_id;

/** A patch with tagged ids and the agents' names as they are shown. */
export interface TaggedPatch { lists: Partial<Whole>; removed: NonNullable<TreePatch["removed"]>; placed: boolean }
export function tagPatch(server: string, p: TreePatch): TaggedPatch {
  const { removed, placed, ...raw } = p;
  const lists = tagDeep(server, raw);
  if (lists.panes) lists.panes = named(lists.panes);
  if (lists.agents) lists.agents = named(lists.agents);
  const gone = Object.entries(removed ?? {}).map(([list, ids]) => [list, ids?.map((id) => tagId(server, id))]);
  return { lists, removed: Object.fromEntries(gone), placed: placed === true };
}

/** Pure. A patch (Rust `node/view.rs`) applied to the tree; what it does not touch stays the same object. */
export function patchTree(t: Tree, p: TaggedPatch): Tree {
  const { lists: x, placed } = p;
  const gone = (list: keyof Whole) => p.removed[list];
  let workspaces = merged(t.workspaces, x.workspaces, gone("workspaces"), workspaceId);
  let tabs = merged(t.tabs, x.tabs, gone("tabs"), tabId);
  let panes = merged(t.panes, x.panes, gone("panes"), paneId);
  let agents = merged(t.agents, x.agents, gone("agents"), paneId);
  if (placed) {
    workspaces = ordered(workspaces, () => 0, (w) => w.number, workspaceId);
    const byWorkspace = placesOf(workspaces, workspaceId);
    tabs = ordered(tabs, (b) => byWorkspace.get(b.workspace_id), pos, tabId);
    const byTab = placesOf(tabs, tabId);
    panes = ordered(panes, (b) => byTab.get(b.tab_id), pos, paneId);
  }
  // An agent stands where its pane does; one can start in a pane that was there.
  if (placed || agents.length > t.agents.length || (x.agents && gone("agents"))) {
    const byPane = placesOf(panes, paneId);
    agents = ordered(agents, (a) => byPane.get(a.pane_id), () => 0, paneId);
  }
  const roles = merged(t.roles ?? [], x.roles, gone("roles"), paneId);
  return { ...t, workspaces, tabs, panes, agents, ...(t.roles || roles.length ? { roles } : {}) };
}

const NOTHING: Omit<NodeView, "server"> = { n: 0, status: { state: "stale", error: null, as_of_ms: null, epoch: null, missing: [] }, tree: null, agents: new Map(), news: [] };

/**
 * One event applied. `"old"`: it is in there already. `"gap"`: one before it
 * is missing, the state has to be asked for whole. So it has with the first of
 * a server (`n` 1) where something is known: it is of a new connection, or
 * comes late, after a state that has it already, and nothing tells which.
 */
export function foldNode(was: NodeView | undefined, e: NodeEvent, keep: Keep = plain): NodeView | "old" | "gap" {
  if (was && e.n === 1) return "gap";
  const v: NodeView = was ?? { ...NOTHING, agents: new Map(), server: e.server };
  if (e.n <= v.n) return "old";
  if (e.n !== v.n + 1) return "gap";
  let tree = v.tree;
  if (e.tree !== undefined) tree = e.tree && keep.whole(tagTree(e.server, e.tree));
  else if (e.patch && tree) tree = keep.patch(tree, tagPatch(e.server, e.patch));
  const agents = e.agents ? keep.agents(v.agents, agentsOf(e.server, e.agents)) : v.agents;
  return { server: e.server, n: e.n, status: e.status, tree, agents, news: e.news ?? v.news };
}

/** The panes whose record differs between the two. */
export function changedPanes(a: NodeView | undefined, b: NodeView | undefined): string[] {
  const x = a?.agents, y = b?.agents;
  if (x === y) return [];
  const out: string[] = [];
  for (const [pane, r] of y ?? []) if (x?.get(pane) !== r) out.push(pane);
  for (const pane of x?.keys() ?? []) if (!y?.has(pane)) out.push(pane);
  return out;
}

export const sameStatus = (a: NodeStatus | undefined, b: NodeStatus | undefined) => a === b || JSON.stringify(a) === JSON.stringify(b);

/** Its tree comes from elsewhere: a poll. */
export const polled = (s: NodeStatus | undefined): boolean => s?.state === "none" || s?.state === "older";

/** Why a request cannot be answered now, or null: it can (or is only not read yet). */
export function heldBy(s: NodeStatus | undefined, away: boolean): "offline" | "stale" | "away" | null {
  if (!s) return null;
  if (s.state === "offline") return "offline";
  if (s.state === "stale" || s.state === "syncing") return "stale";
  return away ? "away" : null;
}

/** The mark beside a node's name: nothing while all is as it should be. */
export type NodeMark = "old" | "syncing" | "older" | "lane";
export function markOfNode(s: NodeStatus | undefined, kind: "herdr" | "deck-server" | undefined, laneDown: boolean): NodeMark | null {
  if (!s || kind !== "deck-server" || s.state === "none") return null;
  if (s.state === "offline" || s.state === "stale") return "old";
  if (s.state === "syncing") return "syncing";
  if (s.state === "older") return "older";
  return laneDown ? "lane" : null;
}

/** One lane to a machine (Rust `lanes::LaneInfo`). */
export interface LaneInfo { machine: string; lane: "talk" | "feed"; state: "idle" | "connecting" | "up" | "down" | "through_talk"; error?: string | null }
/** Why the second connection to `machine` is not there, or null. */
export function laneFault(lanes: readonly LaneInfo[], machine: string | null | undefined): string | null {
  if (!machine) return null;
  const feed = lanes.find((l) => l.machine === machine && l.lane === "feed");
  return feed && (feed.state === "through_talk" || feed.state === "down") ? feed.error || feed.state : null;
}

/** What came of a command to a chat (Rust `node::ops::Outcome`). */
export type Outcome = { state: "ok"; result: unknown } | { state: "refused"; error: string } | { state: "not_confirmed"; error: string };
/** The link broke before the answer: it may have been done. */
export class NotConfirmed extends Error {}

/** A slash-command or model list (`node_dir`). */
export interface Directory { hash: string; kind: "commands" | "models"; items: unknown[] }

/** `deck://chat`: lines of the stream of the chat on screen. */
export interface ChatEvent { gen: number; n: number; server: string; pane_id: string; older: boolean; lines: unknown[] }
