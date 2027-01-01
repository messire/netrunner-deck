import type { ArchiveEntry, RepoGroup } from "./api";
import { matches } from "./archive";

/**
 * The ARCHIVE tree: repository › worktree › session, like the Sessions tree
 * in the sidebar. Where an entry belongs comes from Herdr's worktree facts
 * when it has them (source HERDR) and from the cwd otherwise:
 *   …/.herdr/worktrees/<repo>/<wt>/…  → repo <repo>, worktree <wt>
 *   …/<repo>/.claude/worktrees/<wt>/… → repo <repo>, worktree <wt>
 *   anything else                     → repo = that folder, worktree "root"
 * Pure functions; the component only renders what comes out.
 */
export interface SessionNode { kind: "session"; entry: ArchiveEntry }
export interface WorktreeNode {
  kind: "worktree";
  id: string; // `${repoKey}|${pathKey}`
  name: string; // branch / worktree folder, "root" for the main checkout
  path: string;
  root: boolean; // the repository's own checkout: never removable
  linked: boolean; // a linked git worktree that DELETE may remove
  sessions: SessionNode[];
  /** Runs in this folder, or below it, that the filter does not show: while there are any, the checkout stays. */
  hidden: number;
  lastActive: number;
}
export interface RepoNode {
  kind: "repo";
  id: string; // repo key (lowercased name)
  name: string;
  worktrees: WorktreeNode[];
  sessions: number;
  /** Runs of this repository that the filter does not show. */
  hidden: number;
  lastActive: number;
}

const norm = (p: string) => p.replace(/^\\\\\?\\/, "").replace(/[\\/]+/g, "/").replace(/\/$/, "");
const base = (p: string) => norm(p).split("/").filter(Boolean).pop() ?? p;

export interface Placement { repo: string; repoKey: string; worktree: string; path: string; root: boolean; linked: boolean }

/** Where one entry sits in the tree. */
export function placement(e: ArchiveEntry): Placement {
  const cwd = norm(e.cwd);
  if (e.repo_root) {
    const repo = e.repo_name || base(e.repo_root);
    if (e.linked_worktree) {
      return { repo, repoKey: repo.toLowerCase(), worktree: e.branch || base(cwd), path: cwd, root: false, linked: true };
    }
    return { repo, repoKey: repo.toLowerCase(), worktree: "root", path: norm(e.repo_root), root: true, linked: false };
  }
  let m = /^(.*)\/\.herdr\/worktrees\/([^/]+)\/([^/]+)(\/.*)?$/i.exec(cwd);
  if (m) return { repo: m[2], repoKey: m[2].toLowerCase(), worktree: m[3], path: `${m[1]}/.herdr/worktrees/${m[2]}/${m[3]}`, root: false, linked: true };
  m = /^(.*\/([^/]+))\/\.claude\/worktrees\/([^/]+)(\/.*)?$/i.exec(cwd);
  if (m) return { repo: m[2], repoKey: m[2].toLowerCase(), worktree: m[3], path: `${m[1]}/.claude/worktrees/${m[3]}`, root: false, linked: true };
  const repo = base(cwd) || cwd;
  return { repo, repoKey: repo.toLowerCase(), worktree: "root", path: cwd, root: true, linked: false };
}

/**
 * Group all `entries` of one server into repos › worktrees › sessions, newest activity first at every level. `query` leaves
 * out what does not match; each node counts what was left out of it, so that no action takes a part for the whole.
 */
export function buildArchiveTree(entries: ArchiveEntry[], query = ""): RepoNode[] {
  const repos = new Map<string, RepoNode>();
  const left: { cwd: string; at: Placement }[] = [];
  for (const e of entries) {
    const p = placement(e);
    if (!matches(e, query)) { left.push({ cwd: norm(e.cwd).toLowerCase(), at: p }); continue; }
    let r = repos.get(p.repoKey);
    if (!r) { r = { kind: "repo", id: p.repoKey, name: p.repo, worktrees: [], sessions: 0, hidden: 0, lastActive: 0 }; repos.set(p.repoKey, r); }
    const wid = `${p.repoKey}|${p.path.toLowerCase()}`;
    let w = r.worktrees.find((x) => x.id === wid);
    if (!w) { w = { kind: "worktree", id: wid, name: p.worktree, path: p.path, root: p.root, linked: p.linked, sessions: [], hidden: 0, lastActive: 0 }; r.worktrees.push(w); }
    w.sessions.push({ kind: "session", entry: e });
    w.lastActive = Math.max(w.lastActive, e.last_active_ms);
    r.lastActive = Math.max(r.lastActive, e.last_active_ms);
    r.sessions += 1;
  }
  const byActivity = (a: { lastActive: number }, b: { lastActive: number }) => b.lastActive - a.lastActive;
  const out = [...repos.values()].sort(byActivity);
  for (const r of out) {
    r.hidden = left.filter((x) => x.at.repoKey === r.id).length;
    r.worktrees.sort((a, b) => (a.root === b.root ? byActivity(a, b) : a.root ? -1 : 1));
    for (const w of r.worktrees) {
      const dir = w.path.toLowerCase();
      w.hidden = left.filter((x) => x.at.path.toLowerCase() === dir || `${x.cwd}/`.startsWith(`${dir}/`)).length;
      w.sessions.sort((a, b) => (a.entry.status === b.entry.status ? b.entry.last_active_ms - a.entry.last_active_ms : a.entry.status === "closed" ? -1 : 1));
    }
  }
  return out;
}

/**
 * The delete plan for a node: every session id under it; the last entry of a
 * linked worktree carries the `git worktree remove`. Root checkouts are never
 * removed, only their sessions. A node shown in part by the filter loses the
 * sessions shown and nothing else: no checkout goes with them.
 */
export function deletePlan(node: RepoNode | WorktreeNode): { id: string; removeWorktree: boolean }[] {
  const worktrees = node.kind === "repo" ? node.worktrees : [node];
  const out: { id: string; removeWorktree: boolean }[] = [];
  for (const w of worktrees) {
    const whole = !node.hidden && !w.hidden;
    w.sessions.forEach((s, i) => out.push({ id: s.entry.id, removeWorktree: whole && w.linked && !w.root && i === w.sessions.length - 1 }));
  }
  return out;
}

/** A section of the tree: one user group (or the main group, `group: null`) and the repos in it. */
export interface GroupSection { group: RepoGroup | null; repos: RepoNode[] }

/**
 * Split repos into the user's groups, in the groups' order, main group first.
 * Repo membership is by repo key (lowercased name); a group keeps its place
 * even when none of its repos is in the current scan, so it can be renamed or
 * removed. Hidden groups are returned too — the view decides what to draw.
 */
export function groupRepos(repos: RepoNode[], groups: RepoGroup[]): GroupSection[] {
  const owner = new Map<string, RepoGroup>();
  for (const g of groups) for (const r of g.repos) if (!owner.has(r.toLowerCase())) owner.set(r.toLowerCase(), g);
  const main: GroupSection = { group: null, repos: [] };
  const sections = new Map<string, GroupSection>(groups.map((g) => [g.id, { group: g, repos: [] }]));
  for (const r of repos) {
    const g = owner.get(r.id);
    (g ? sections.get(g.id)! : main).repos.push(r);
  }
  return [main, ...groups.map((g) => sections.get(g.id)!)];
}

/** Groups with `repoKey` moved into `groupId` (null = main group); the very same list when it stands there already. */
export function moveRepo(groups: RepoGroup[], repoKey: string, groupId: string | null): RepoGroup[] {
  const key = repoKey.toLowerCase();
  const at = groups.filter((g) => g.repos.some((r) => r.toLowerCase() === key));
  if (at.length === (groupId === null ? 0 : 1) && (groupId === null || at[0].id === groupId)) return groups;
  return groups.map((g) => ({
    ...g,
    repos: g.id === groupId ? [...g.repos.filter((r) => r.toLowerCase() !== key), key] : g.repos.filter((r) => r.toLowerCase() !== key),
  }));
}

/**
 * Which groups a tab hides: each tab (ARCHIVE, HARNESS) keeps its own set in
 * the webview's storage under `deck.hiddenGroups.<tab>`. A tab without one
 * yet (null) follows the groups' shared `hidden` flag, the one setting there
 * was before, until its eye is first clicked.
 */
export function storedHiddenGroups(tab: string, storage: Pick<Storage, "getItem"> | null = safeStorage()): Set<string> | null {
  try {
    const raw = storage?.getItem(`deck.hiddenGroups.${tab}`);
    return raw ? new Set(JSON.parse(raw) as string[]) : null;
  } catch { return null; }
}
export const hiddenGroups = (stored: ReadonlySet<string> | null, groups: RepoGroup[]): ReadonlySet<string> =>
  stored ?? new Set(groups.filter((g) => g.hidden).map((g) => g.id));
/** The tab's set with `id` flipped, saved. */
export function toggleHiddenGroup(tab: string, current: ReadonlySet<string>, id: string, storage: Pick<Storage, "setItem"> | null = safeStorage()): Set<string> {
  const next = new Set(current);
  if (next.has(id)) next.delete(id); else next.add(id);
  try { storage?.setItem(`deck.hiddenGroups.${tab}`, JSON.stringify([...next])); } catch { /* storage unavailable */ }
  return next;
}
function safeStorage(): Storage | null { try { return localStorage; } catch { return null; } }

/**
 * Whether a group is drawn in one server's section: when it has repositories
 * there, or none anywhere (a new group, still to be filled). A group whose
 * repositories all live on other machines is left out of this one.
 */
export const groupShownHere = (group: RepoGroup, reposHere: number) => reposHere > 0 || group.repos.length === 0;
