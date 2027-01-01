import type { Agent, AgentStatus, Pane, Role, Tab, Tree, Workspace } from "./api";
import { indexTree, labelOf, type TreeIndex } from "./tree";

/**
 * RUNS › ORCHESTRATORS (#50–#52): the model behind the MAIN cards, their
 * worker matrices and the standalone chats, for one server. Pure, covered by
 * `orchestra.test.ts`.
 *
 * Only what the server says counts (`Tree.roles`, ADR 0011): MAIN is its
 * flag, "who started whom" its `started_by`, FAILED its `failed`. Nothing is
 * guessed from a name, a path, a tab or a branch. Nesting is for counting
 * and for finding a chat; the panel never draws it as a tree of rows.
 * States and counts are read from the tree's items each time: who draws them
 * keeps them (`createMemo`), and the model stands while only they change.
 */

/** One cell's state in the matrix (and a problem row's word). */
export type CellState = "run" | "input" | "failed" | "idle" | "unknown";

export interface Chat {
  /** Pane id, server-tagged in a merged tree: the key of the chat everywhere. */
  id: string;
  pane: Pane;
  agent: Agent | null;
  tab: Tab | null;
  workspace: Workspace | null;
  status: AgentStatus;
  state: CellState;
  /** Its row's name: its tab's when it is the tab's only pane. */
  label: string;
  main: boolean;
  /** The chat that started it, when that one is still open. */
  owner: string | null;
  /** It names an owner that is gone (or a chain that runs in a circle). */
  orphan: boolean;
}

export interface Counts { run: number; input: number; failed: number; idle: number; unknown: number; total: number }

/** A MAIN (or another chat with workers, or the chats whose owner is gone) and everything under it. */
export interface Card {
  /** The owner's pane id, or `orphans:<server>` for the group without an owner. */
  id: string;
  chat: Chat | null;
  label: string;
  /** Every live chat under it, once each, grouped by the chat that started it (stable order). */
  members: Chat[];
  counts: Counts;
  /** Members waiting for the user or failed, in the members' order. */
  problems: Chat[];
}

export interface ServerOrchestra {
  mains: Card[];
  /** Chats started by someone who is gone, with everything under them. */
  orphans: Card | null;
  /** Chats nobody started and not MAIN; `card` when they started workers of their own. */
  standalone: { chat: Chat; card: Card | null }[];
  /** Workers that need the user (INPUT or FAILED) on this server, each counted once. */
  attention: number;
}

/** What a chat's state is: its status first; FAILED only while no new turn has begun. */
export function stateOf(status: AgentStatus, failed: boolean): CellState {
  if (status === "working") return "run";
  if (status === "blocked") return "input";
  if (failed) return "failed";
  if (status === "idle" || status === "done") return "idle";
  return "unknown";
}

export const needsUser = (c: Chat) => c.state === "input" || c.state === "failed";

const emptyCounts = (): Counts => ({ run: 0, input: 0, failed: 0, idle: 0, unknown: 0, total: 0 });
export function countOf(chats: Chat[]): Counts {
  const n = emptyCounts();
  for (const c of chats) { n[c.state] += 1; n.total += 1; }
  return n;
}

/** The chats of a tree: panes with an agent (a plain shell is not a chat; DAEMONS are not panes). `ix`: the index of `t`, when the caller has it. */
export function chatsOf(t: Tree | undefined, ix: TreeIndex = indexTree(t)): Map<string, Chat> {
  const out = new Map<string, Chat>();
  if (!t) return out;
  const roles = new Map<string, Role>((t.roles ?? []).map((r) => [r.pane_id, r] as const));
  const spaces = new Map(t.workspaces.map((w) => [w.workspace_id, w] as const));
  for (const pane of t.panes) {
    const agent = ix.agents.get(pane.pane_id) ?? null;
    if (!agent && !pane.agent) continue;
    const role = roles.get(pane.pane_id);
    const status = (): AgentStatus => agent?.agent_status ?? pane.agent_status ?? "unknown";
    out.set(pane.pane_id, {
      id: pane.pane_id, pane, agent, tab: ix.tabs.get(pane.tab_id) ?? null, workspace: spaces.get(pane.workspace_id) ?? null,
      // Read each time: a status changes in place (liveTree.ts).
      get status() { return status(); },
      get state() { return stateOf(status(), role?.failed === true); },
      label: labelOf(ix, pane),
      main: role?.main === true,
      owner: null,
      orphan: false,
    });
  }
  for (const c of out.values()) {
    const by = roles.get(c.id)?.started_by;
    if (!by || by === c.id) continue;
    if (out.has(by)) c.owner = by; else c.orphan = true;
  }
  // A chain that runs in a circle has no top: its chats are treated as orphans.
  const top = (c: Chat): boolean => {
    const seen = new Set<string>();
    for (let at: Chat | undefined = c; at; at = at.owner ? out.get(at.owner) : undefined) {
      if (seen.has(at.id)) return false;
      seen.add(at.id);
    }
    return true;
  };
  for (const c of out.values()) if (c.owner && !top(c)) { c.owner = null; c.orphan = true; }
  return out;
}

/** Owner → the chats it started, in the tree's order. */
function childrenOf(chats: Map<string, Chat>): Map<string, Chat[]> {
  const out = new Map<string, Chat[]>();
  for (const c of chats.values()) if (c.owner) (out.get(c.owner) ?? out.set(c.owner, []).get(c.owner)!).push(c);
  return out;
}

/**
 * Every chat under `roots` (all levels, roots excluded), once each: the
 * workers of one owner side by side, owners in the order they are met.
 */
function membersUnder(roots: Chat[], kids: Map<string, Chat[]>): Chat[] {
  const seen = new Set(roots.map((r) => r.id));
  const out: Chat[] = [];
  const queue = [...roots];
  for (let i = 0; i < queue.length; i++) {
    for (const k of kids.get(queue[i].id) ?? []) {
      if (seen.has(k.id)) continue;
      seen.add(k.id);
      out.push(k);
      queue.push(k);
    }
  }
  return out;
}

function card(id: string, chat: Chat | null, label: string, members: Chat[]): Card {
  return { id, chat, label, members, get counts() { return countOf(members); }, get problems() { return members.filter(needsUser); } };
}

/** The ORCHESTRATORS view of one server's tree (`server`: its id, "" for a single-server Deck). */
export function buildOrchestra(t: Tree | undefined, server = "", chats = chatsOf(t)): ServerOrchestra {
  const kids = childrenOf(chats);
  const all = [...chats.values()];
  const mains = all.filter((c) => c.main).map((c) => card(c.id, c, c.label, membersUnder([c], kids)));
  // The chats whose owner is gone are the tops of the group without an owner (a MAIN keeps its own card).
  const lost = all.filter((c) => c.orphan && !c.main);
  const orphans = lost.length ? card(`orphans:${server}`, null, "", [...lost, ...membersUnder(lost, kids)]) : null;
  const standalone = all
    .filter((c) => !c.main && !c.owner && !c.orphan)
    .map((c) => {
      const under = membersUnder([c], kids);
      return { chat: c, card: under.length ? card(c.id, c, c.label, under) : null };
    });
  // Attention: workers of MAINs and of the ownerless group, each once (a nested MAIN is under two cards).
  const theirs = [...new Set([...mains, ...(orphans ? [orphans] : [])].flatMap((k) => k.members))];
  return { mains, orphans, standalone, get attention() { return theirs.filter(needsUser).length; } };
}

/** Works, waits for the user or failed: what RUNS' ACTIVE filter keeps. */
export const chatActive = (c: Chat): boolean => c.state === "run" || c.state === "input" || c.state === "failed";

/** Busy or waiting: the chat itself or anything under it works, waits or failed. */
export const cardActive = (k: Card): boolean => (!!k.chat && chatActive(k.chat)) || k.members.some(chatActive);

/** What RUNS' ACTIVE filter keeps in the MAIN group: every MAIN (the way into its chat, asleep or not), else busy or waiting cards. */
export const cardShown = (k: Card): boolean => !!k.chat?.main || cardActive(k);

/** The chain of owners above a chat, top first (names). */
export function chainOf(chats: ReadonlyMap<string, Chat>, c: Chat): string[] {
  const out: string[] = [];
  const seen = new Set<string>([c.id]);
  for (let at = c.owner ? chats.get(c.owner) : undefined; at && !seen.has(at.id); at = at.owner ? chats.get(at.owner) : undefined) {
    seen.add(at.id);
    out.unshift(at.label);
  }
  return out;
}

/** Where the way back from a chat leads: the MAIN over it, or nowhere because that one is closed. */
export type Controller = { kind: "main"; chat: Chat } | { kind: "gone" };

/**
 * The MAIN a chat works for (#258): the nearest one up the chain of who started whom, however deep the chat is – by what the
 * server says alone, never by a name, a place in the list or what was open before. None for a MAIN itself, for a chat nobody
 * started and under a chat that is no MAIN; `gone` when the chain ends in an owner that is not open any more.
 */
export function controllerOf(chats: ReadonlyMap<string, Chat>, id: string): Controller | null {
  const self = chats.get(id);
  if (!self || self.main) return null;
  const seen = new Set<string>();
  for (let at = self; !seen.has(at.id);) {
    seen.add(at.id);
    if (at.main) return { kind: "main", chat: at };
    const up = at.owner ? chats.get(at.owner) : undefined;
    if (!up) return at.orphan ? { kind: "gone" } : null;
    at = up;
  }
  return { kind: "gone" };
}

/** Where a chat works: its repository (or space), and its branch when that says more. */
export function whereOf(c: Chat): { repo: string; branch: string | null } {
  const w = c.workspace;
  const repo = w?.worktree?.repo_name ?? w?.label ?? "";
  const branch = w?.worktree?.branch ?? null;
  return { repo, branch: branch && branch !== repo ? branch : null };
}

/** A problem row's short path: `REPO / name`. */
export const shortPath = (c: Chat): string => [whereOf(c).repo, c.label].filter(Boolean).join(" / ");

/** Matches a search in a card: the name, the repository, the branch or the folder. */
export function matches(c: Chat, query: string): boolean {
  const q = query.trim().toLowerCase();
  if (!q) return true;
  const w = whereOf(c);
  return [c.label, w.repo, w.branch ?? "", c.pane.cwd ?? ""].some((x) => x.toLowerCase().includes(q));
}

/** Servers of a merged tree that know orchestrators. */
export const orchestraServers = (t: Tree | undefined): string[] => t?.orchestras ?? [];

/** RUNS: the view picked by hand, kept apart from the theme and the lexicon (`deck.runs.view`). */
export type RunsView = "repositories" | "orchestrators";
export const VIEW_KEY = "deck.runs.view";
export function loadView(storage: Pick<Storage, "getItem"> | undefined): RunsView {
  try { return storage?.getItem(VIEW_KEY) === "orchestrators" ? "orchestrators" : "repositories"; } catch { return "repositories"; }
}
export function saveView(storage: Pick<Storage, "setItem"> | undefined, v: RunsView): void {
  try { storage?.setItem(VIEW_KEY, v); } catch { /* storage unavailable */ }
}
