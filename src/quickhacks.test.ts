import { describe, expect, it } from "vitest";
import type { Hack, HarnessRepo, WorktreeInfo } from "./api";
import { filterItems, hackFacts, hackFrom, hackItemIn, hackPrompt, hackable, hacksViewOf, launchLabel, moveHack, sharesName, transferHack, withIcon, worktreeChoices } from "./quickhacks";

const item = (kind: string, name: string, description = "", argument_hint?: string) => ({ kind, name, path: `/${name}.md`, size: 1, mtime_ms: 0, local: false, tags: [], description, argument_hint });
const repo: HarnessRepo = { key: "atlas", name: "Atlas", root: "C:/r", personal: false, exists: true, items: [item("skill", "weekly-report", "Report", "<period>"), item("command", "git/sync"), item("agent", "x"), item("claude_md", "CLAUDE.md")] };

describe("quickhacks", () => {
  it("only skills and commands are hackable; a hack remembers its source repo and hint", () => {
    expect(hackable(repo.items).map((i) => i.name)).toEqual(["weekly-report", "git/sync"]);
    const h = hackFrom(repo, repo.items[1]);
    expect(h).toMatchObject({ name: "sync", kind: "command", source: "project", repo_key: "atlas", repo_name: "Atlas" });
    const p = hackFrom({ ...repo, personal: true }, repo.items[0]);
    expect(p).toMatchObject({ source: "personal", repo_key: null, argument_hint: "<period>" });
    expect(hackPrompt(p, " 7d ")).toBe("/weekly-report 7d");
    expect(hackPrompt(p, "")).toBe("/weekly-report");
  });
  it("filters by words; worktrees: main first, no bare/prunable", () => {
    expect(filterItems(repo.items, "weekly").map((i) => i.name)).toEqual(["weekly-report"]);
    const wts: WorktreeInfo[] = [
      { path: "C:/r/.herdr/b", branch: "feat-b", is_bare: false, is_detached: false, is_prunable: false, is_linked_worktree: true, label: "feat-b" },
      { path: "C:/r", branch: "main", is_bare: false, is_detached: false, is_prunable: false, is_linked_worktree: false, label: "main" },
      { path: "C:/r/.herdr/gone", branch: "gone", is_bare: false, is_detached: false, is_prunable: true, is_linked_worktree: true, label: "gone" },
      { path: "C:/r/.herdr/a", branch: "feat-a", is_bare: false, is_detached: false, is_prunable: false, is_linked_worktree: true, label: "feat-a" },
    ];
    expect(worktreeChoices(wts).map((w) => w.label)).toEqual(["main", "feat-a", "feat-b"]);
    expect(launchLabel(hackFrom(repo, repo.items[0]), wts[1])).toBe("/weekly-report · main");
  });
});

describe("quickhacks COPY TO / MOVE TO", () => {
  const item = (name: string, kind: string, path: string) => ({ kind, name, path, size: 1, mtime_ms: 0, local: false, tags: [] });
  const there: HarnessRepo[] = [
    { key: "personal", name: "Personal", root: "/home/u/.claude", personal: true, exists: true, items: [item("daily-report", "skill", "/home/u/.claude/skills/daily-report/SKILL.md")] },
  ];
  const hack = (id: string, name: string, server: string | null): Hack => ({ id, name, kind: "skill", source: "personal", path: `C:/x/${name}`, server });
  const hacks = [hack("a", "daily-report", "local"), hack("b", "weekly-report", "local")];

  it("finds the same entry in the target harness", () => {
    expect(hackItemIn(hacks[0], there)?.path).toBe("/home/u/.claude/skills/daily-report/SKILL.md");
    expect(hackItemIn(hacks[1], there)).toBeNull();
    expect(hackItemIn(hacks[1], undefined)).toBeUndefined();
  });

  it("copies next to the original, pointing at the target's file", () => {
    const out = transferHack(hacks, "a", "remote", false, there);
    expect(out.map((h) => h.server)).toEqual(["local", "remote", "local"]);
    expect(out[1].path).toBe("/home/u/.claude/skills/daily-report/SKILL.md");
    expect(out[1].id).not.toBe("a");
    expect(transferHack(out, "a", "remote", false, there)).toBe(out);
  });

  it("moves by re-homing, even when the target lacks the entry", () => {
    const out = transferHack(hacks, "b", "remote", true, there);
    expect(out.map((h) => [h.id, h.server])).toEqual([["a", "local"], ["b", "remote"]]);
    expect(out[1].path).toBe("C:/x/weekly-report");
  });
});

describe("quickhacks slots (#60-#62)", () => {
  const hack = (id: string, o: Partial<Hack> = {}): Hack => ({ id, name: id, kind: "skill", source: "personal", path: `/${id}.md`, server: "s1", argument_hint: "<a>", ...o });
  const all = [hack("a"), hack("x", { server: "s2" }), hack("b"), hack("c")];
  const s1 = all.filter((h) => h.server === "s1");

  it("a new slot has the default icon; a changed one changes nothing else", () => {
    expect(hackFrom(repo, repo.items[0]).icon).toBe("quickhack.report");
    const out = withIcon(all, "b", "quickhack.fire");
    expect(out.map((h) => h.id)).toEqual(["a", "x", "b", "c"]);
    expect(out[2]).toEqual({ ...all[2], icon: "quickhack.fire" });
    expect(out[0]).toBe(all[0]);
    expect(transferHack(out, "b", "s2", false, undefined).find((h) => h.server === "s2" && h.name === "b")?.icon).toBe("quickhack.fire");
  });
  it("moves past its neighbour on the same server, not past another server's slot between them", () => {
    expect(moveHack(all, "b", -1, s1).map((h) => h.id)).toEqual(["b", "x", "a", "c"]);
    expect(moveHack(all, "a", -1, s1)).toBe(all);
    expect(moveHack(all, "c", 1, s1)).toBe(all);
  });
  it("the remembered view, Compact when there is none", () => {
    expect(["icons", "compact", "text", null, "wall"].map(hacksViewOf)).toEqual(["icons", "compact", "text", "compact", "compact"]);
  });
  it("the tooltip has only what is known, the arguments as written", () => {
    const hint = "<from 2026-11-01T00:00> <to> [--channel #a|#b]";
    expect(hackFacts(hack("a", { argument_hint: hint, description: " One. " }), undefined)).toEqual({ name: "/a", source: "personal", missing: false, description: "One.", params: hint });
    expect(hackFacts(hack("a", { argument_hint: undefined }), [])).toEqual({ name: "/a", source: "personal", missing: true, description: "", params: "" });
    // What an old pin did not keep comes from the harness.
    expect(hackFacts(hack("weekly-report", { source: "project", repo_name: "Atlas", argument_hint: null }), [repo])).toMatchObject({ source: "Atlas", missing: false, description: "Report", params: "<period>" });
  });
  it("says where a slot is from only when another one has its name", () => {
    const two = [hack("a", { name: "review" }), hack("b", { name: "review", source: "project", repo_name: "Atlas" }), hack("c")];
    expect(two.map((h) => sharesName(h, two))).toEqual([true, true, false]);
  });
});
