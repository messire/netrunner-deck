import { describe, expect, it } from "vitest";
import type { ArchiveEntry, HarnessRepo } from "./api";
import { byKind, kindLabel, harnessRepos, matchHarness, sectionHarness, splitFrontmatter, tagCounts, untagged, findTags, chosenTags, toggledTag } from "./harness";

const entry = (o: Partial<ArchiveEntry>): ArchiveEntry => ({
  id: "x", source: "herdr", label: "", repo_name: null, branch: null, cwd: "", repo_root: null, linked_worktree: false, sessions: [],
  last_active_ms: 0, prompt: null, prompts: [], summary: null, summary_state: "none", summary_error: null, status: "closed", restored_at_ms: null, restored_workspace_id: null,
  ...o,
} as ArchiveEntry);

describe("harnessRepos", () => {
  it("one repo per key with its main checkout, newest first; root sessions beat worktree-derived roots", () => {
    const repos = harnessRepos([
      entry({ cwd: "C:/Users/me/.herdr/worktrees/Atlas/feature-x", repo_root: "\\\\?\\C:\\Workspace\\repos\\Atlas", repo_name: "Atlas", linked_worktree: true, last_active_ms: 50 }),
      entry({ cwd: "C:/Workspace/repos/Atlas", repo_root: "C:/Workspace/repos/Atlas", repo_name: "Atlas", last_active_ms: 10 }),
      entry({ cwd: "C:/Workspace/netrunner-deck", last_active_ms: 99 }),
      entry({ cwd: "C:/Users/me/.herdr/worktrees/Orphan/wt-1", last_active_ms: 70 }),
    ]);
    expect(repos).toEqual([
      { key: "netrunner-deck", name: "netrunner-deck", root: "C:/Workspace/netrunner-deck" },
      { key: "atlas", name: "Atlas", root: "C:/Workspace/repos/Atlas" },
    ]);
  });
});

const hr = (key: string, personal = false, items: HarnessRepo["items"] = []): HarnessRepo => ({ key, name: key, root: "/" + key, personal, exists: true, items });

describe("sectionHarness", () => {
  it("personal is pinned first; the rest follow the archive groups", () => {
    const { personal, sections } = sectionHarness([hr("personal", true), hr("a"), hr("b"), hr("c")], [{ id: "g1", name: "Work", repos: ["B", "c"], hidden: false }]);
    expect(personal?.key).toBe("personal");
    expect(sections.map((s) => [s.group?.name ?? "main", s.repos.map((r) => r.key)])).toEqual([["main", ["a"]], ["Work", ["b", "c"]]]);
  });
});

describe("byKind / matchHarness", () => {
  const items = [
    { kind: "skill", name: "deploy", path: "/a/.claude/skills/deploy/SKILL.md", size: 1, mtime_ms: 0, local: false, tags: ["devops"], description: "Ship a release" },
    { kind: "skill", name: "analyze", path: "/a/.claude/skills/analyze/SKILL.md", size: 1, mtime_ms: 0, local: false, tags: ["analytics", "sql"] },
    { kind: "skill", name: "zzz", path: "/a/.claude/skills/zzz/SKILL.md", size: 1, mtime_ms: 0, local: false, tags: [] },
    { kind: "claude_md", name: "CLAUDE.md", path: "/a/CLAUDE.md", size: 1, mtime_ms: 0, local: false, tags: [] },
    { kind: "settings", name: "settings.local.json", path: "/a/.claude/settings.local.json", size: 1, mtime_ms: 0, local: true, tags: [] },
  ];
  it("groups items in a fixed kind order; inside a kind by name, whatever the tags", () => {
    expect(byKind(items).map((g) => [kindLabel(g.kind), g.items.map((i) => i.name)])).toEqual([["INSTRUCTIONS", ["CLAUDE.md"]], ["SETTINGS", ["settings.local.json"]], ["SKILLS", ["analyze", "deploy", "zzz"]]]);
  });
  it("text filters by repo name, item, kind or description — not tags; selected tags narrow by any-of", () => {
    const repos = [hr("alpha", false, items), hr("beta", false, items)];
    expect(matchHarness(repos, "alp").map((r) => [r.key, r.items.length])).toEqual([["alpha", 5]]);
    expect(matchHarness(repos, "skill dep").map((r) => [r.key, r.items.map((i) => i.name)])).toEqual([["alpha", ["deploy"]], ["beta", ["deploy"]]]);
    expect(matchHarness(repos, "release").map((r) => r.items.map((i) => i.name))).toEqual([["deploy"], ["deploy"]]);
    expect(matchHarness(repos, "sql")).toEqual([]);
    expect(matchHarness(repos, "", new Set(["sql", "devops"])).map((r) => r.items.map((i) => i.name))).toEqual([["deploy", "analyze"], ["deploy", "analyze"]]);
    expect(matchHarness(repos, "alpha", new Set(["sql"])).map((r) => [r.key, r.items.map((i) => i.name)])).toEqual([["alpha", ["analyze"]]]);
    expect(matchHarness(repos, "")).toBe(repos);
  });
  it("counts tags and the items CLASSIFY would still tag", () => {
    expect(tagCounts(items)).toEqual([{ tag: "analytics", n: 1 }, { tag: "devops", n: 1 }, { tag: "sql", n: 1 }]);
    expect(untagged(items)).toBe(1);
  });
});

describe("splitFrontmatter", () => {
  it("splits fields from the body and keeps continued lines", () => {
    const r = splitFrontmatter("---\nname: deploy\ndescription: ship it\ntags:\n  - ops\n  - ci\n---\n# Title\nbody");
    expect(r.fields).toEqual([{ key: "name", value: "deploy" }, { key: "description", value: "ship it" }, { key: "tags", value: "- ops\n- ci" }]);
    expect(r.body).toBe("# Title\nbody");
  });
  it("leaves files without (closed) frontmatter whole", () => {
    expect(splitFrontmatter("# Title\n---\nx: 1\n---").fields).toEqual([]);
    expect(splitFrontmatter("---\nname: x\nno end").body).toBe("---\nname: x\nno end");
    expect(splitFrontmatter("---\r\nname: x\r\n---\r\nbody").body).toBe("body");
  });
});

describe("the filter of tags (#260)", () => {
  const counts = [{ tag: "feature-flags", n: 9 }, { tag: "Flaky", n: 2 }, { tag: "договоры", n: 1 }];
  it("finds a tag by any part of it, with or without #, whatever the case", () => {
    const found = (q: string) => findTags(counts, q).map((t) => t.tag);
    expect(found("fla")).toEqual(["feature-flags", "Flaky"]);
    expect(found("#FLAGS feature")).toEqual(["feature-flags"]);
    expect(found("Догов")).toEqual(["договоры"]);
    expect(found(" # ")).toEqual(["feature-flags", "Flaky", "договоры"]);
    expect(found("none")).toEqual([]);
  });
  it("a press puts a tag on and takes it off; the set given is left as it was", () => {
    const one = new Set(["a"]), two = toggledTag(one, "b");
    expect([...two]).toEqual(["a", "b"]);
    expect([...toggledTag(two, "a")]).toEqual(["b"]);
    expect([...one]).toEqual(["a"]);
  });
  it("the chosen stand in the order of choice, also one no file carries any more", () => {
    expect(chosenTags(new Set(["gone", "Flaky"]), counts)).toEqual([{ tag: "gone", n: 0 }, { tag: "Flaky", n: 2 }]);
  });
});
