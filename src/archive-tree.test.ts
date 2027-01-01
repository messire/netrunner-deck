import { describe, expect, it } from "vitest";
import type { ArchiveEntry, RepoGroup } from "./api";
import { buildArchiveTree, deletePlan, groupRepos, groupShownHere, hiddenGroups, moveRepo, placement, storedHiddenGroups, toggleHiddenGroup } from "./archive-tree";

const e = (over: Partial<ArchiveEntry>): ArchiveEntry => ({
  id: "x", source: "claude", label: "L", cwd: "C:\\x", linked_worktree: false, sessions: [], last_active_ms: 1, prompts: 1,
  summary_state: "none", status: "closed", ...over,
});

describe("placement", () => {
  it("Herdr linked worktree: repo from repo_name, worktree from branch", () => {
    const p = placement(e({ source: "herdr", repo_name: "Atlas-Tools", repo_root: "\\\\?\\C:\\Workspace\\Atlas-Tools", branch: "auto-recover", linked_worktree: true, cwd: "C:/Users/me/.herdr/worktrees/Atlas-Tools/auto-recover" }));
    expect(p).toMatchObject({ repo: "Atlas-Tools", worktree: "auto-recover", root: false, linked: true });
  });
  it("Herdr primary checkout → root worktree at repo_root", () => {
    const p = placement(e({ source: "herdr", repo_name: "Atlas", repo_root: "\\\\?\\C:\\Workspace\\Atlas", linked_worktree: false, cwd: "C:/Workspace/Atlas" }));
    expect(p).toMatchObject({ repo: "Atlas", worktree: "root", root: true, linked: false, path: "C:/Workspace/Atlas" });
  });
  it("cwd under .herdr/worktrees/<repo>/<wt> (even deeper) → that worktree", () => {
    const p = placement(e({ cwd: "C:\\Users\\me\\.herdr\\worktrees\\Atlas-Tools\\b1-tree\\src\\sub" }));
    expect(p).toMatchObject({ repo: "Atlas-Tools", worktree: "b1-tree", linked: true, path: "C:/Users/me/.herdr/worktrees/Atlas-Tools/b1-tree" });
  });
  it("cwd under <repo>/.claude/worktrees/<wt> → repo is the folder above .claude", () => {
    const p = placement(e({ cwd: "C:\\Workspace\\repos\\Atlas\\.claude\\worktrees\\869eaq0qu-attr" }));
    expect(p).toMatchObject({ repo: "Atlas", worktree: "869eaq0qu-attr", linked: true });
  });
  it("plain folder → repo named after it, root worktree", () => {
    expect(placement(e({ cwd: "C:\\Workspace\\netrunner-deck" }))).toMatchObject({ repo: "netrunner-deck", worktree: "root", root: true, linked: false });
  });
});

describe("buildArchiveTree / deletePlan", () => {
  const entries = [
    e({ id: "a", cwd: "C:\\Workspace\\Atlas", last_active_ms: 5 }),
    e({ id: "b", cwd: "C:\\Users\\me\\.herdr\\worktrees\\Atlas\\wt1", last_active_ms: 9 }),
    e({ id: "c", cwd: "C:\\Users\\me\\.herdr\\worktrees\\Atlas\\wt1", last_active_ms: 2, status: "restored" }),
    e({ id: "d", cwd: "C:\\Users\\me\\.herdr\\worktrees\\Atlas\\wt1", last_active_ms: 3 }),
    e({ id: "z", cwd: "D:\\other", last_active_ms: 7, prompt: "needle" }),
  ];
  it("groups repo › worktree › session, root first, newest activity first, restored last", () => {
    const tree = buildArchiveTree(entries);
    expect(tree.map((r) => r.name)).toEqual(["Atlas", "other"]);
    const atlas = tree[0];
    expect(atlas.sessions).toBe(4);
    expect(atlas.worktrees.map((w) => w.name)).toEqual(["root", "wt1"]);
    expect(atlas.worktrees[1].sessions.map((s) => s.entry.id)).toEqual(["b", "d", "c"]);
    expect(atlas.worktrees[1].lastActive).toBe(9);
  });
  it("case-insensitive repo keys merge Atlas and atlas", () => {
    const tree = buildArchiveTree([e({ id: "1", cwd: "C:\\a\\Atlas" }), e({ id: "2", cwd: "c:\\A\\atlas" })]);
    expect(tree).toHaveLength(1);
  });
  it("query filters sessions before grouping", () => {
    const tree = buildArchiveTree(entries, "needle");
    expect(tree.map((r) => r.name)).toEqual(["other"]);
  });
  it("deletePlan: every session under the node; the linked worktree goes with its last session, root never", () => {
    const tree = buildArchiveTree(entries);
    expect(deletePlan(tree[0].worktrees[1])).toEqual([{ id: "b", removeWorktree: false }, { id: "d", removeWorktree: false }, { id: "c", removeWorktree: true }]);
    expect(deletePlan(tree[0].worktrees[0])).toEqual([{ id: "a", removeWorktree: false }]);
    expect(deletePlan(tree[0]).map((x) => x.id)).toEqual(["a", "b", "d", "c"]);
  });
});

describe("groupRepos / moveRepo", () => {
  const repos = buildArchiveTree([e({ id: "1", cwd: "C:\\w\\Atlas" }), e({ id: "2", cwd: "C:\\w\\notes" }), e({ id: "3", cwd: "C:\\w\\deck" })]);
  const groups = [{ id: "p", name: "Personal", repos: ["NOTES", "gone"], hidden: true }, { id: "e", name: "Empty", repos: [], hidden: false }];
  it("main group first, then the user's groups in order; membership by case-insensitive key", () => {
    const sec = groupRepos(repos, groups);
    expect(sec.map((s) => s.group?.name ?? "main")).toEqual(["main", "Personal", "Empty"]);
    expect(sec[0].repos.map((r) => r.name).sort()).toEqual(["Atlas", "deck"]);
    expect(sec[1].repos.map((r) => r.name)).toEqual(["notes"]);
    expect(sec[2].repos).toEqual([]);
  });
  it("moveRepo gives the same list back when nothing changes, and heals a repo that stood twice", () => {
    expect(moveRepo(groups, "Notes", "p")).toBe(groups);
    expect(moveRepo(groups, "deck", null)).toBe(groups);
    const twice = [{ ...groups[0], repos: ["deck"] }, { ...groups[1], repos: ["Deck"] }];
    expect(moveRepo(twice, "deck", "e").map((g) => g.repos)).toEqual([[], ["deck"]]);
  });
  it("moveRepo puts a repo in exactly one group, or back to main with null", () => {
    const moved = moveRepo(groups, "Atlas", "e");
    expect(moved[1].repos).toEqual(["atlas"]);
    const back = moveRepo(moved, "atlas", null);
    expect(back.every((g) => !g.repos.includes("atlas"))).toBe(true);
    expect(moveRepo(groups, "notes", "e").map((g) => g.repos)).toEqual([["gone"], ["notes"]]);
  });
});

describe("per-tab hidden groups", () => {
  const groups: RepoGroup[] = [{ id: "a", name: "A", repos: ["x"], hidden: true }, { id: "b", name: "B", repos: [], hidden: false }];
  const mem = () => { const m = new Map<string, string>(); return { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v) }; };
  it("starts from the shared flag, then each tab keeps its own set", () => {
    const st = mem();
    expect([...hiddenGroups(storedHiddenGroups("harness", st), groups)]).toEqual(["a"]);
    toggleHiddenGroup("harness", hiddenGroups(null, groups), "a", st);
    expect([...hiddenGroups(storedHiddenGroups("harness", st), groups)]).toEqual([]);
    expect([...hiddenGroups(storedHiddenGroups("archive", st), groups)]).toEqual(["a"]);
    toggleHiddenGroup("archive", hiddenGroups(null, groups), "b", st);
    expect([...hiddenGroups(storedHiddenGroups("archive", st), groups)].sort()).toEqual(["a", "b"]);
    expect([...hiddenGroups(storedHiddenGroups("harness", st), groups)]).toEqual([]);
  });
  it("draws a group on a server only with repos there, or none anywhere", () => {
    expect(groupShownHere(groups[0], 0)).toBe(false);
    expect(groupShownHere(groups[0], 2)).toBe(true);
    expect(groupShownHere(groups[1], 0)).toBe(true);
  });
});
