import { describe, expect, it } from "vitest";
import type { ArchiveEntry, HarnessRepo } from "./api";
import { byKind, kindLabel, harnessRepos, matchHarness, sectionHarness, splitFrontmatter, tagCounts, untagged, equipment, hideSecrets } from "./harness";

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
  it("groups items in a fixed kind order; inside a kind tagged first, by first tag then name", () => {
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

describe("equipment (#240)", () => {
  const some = (kind: string, n: number) => Array.from({ length: n }, (_, i) => ({ kind, name: `${kind}${i}`, path: `${kind}/${i}`, size: 1, mtime_ms: 0, local: false, tags: [] }));
  const kinds = (c: { kind: string }[][]) => c.map((x) => x.map((g) => g.kind));
  it("what it is told and set up with over the area, what it can do under it; no empty column, nothing lost", () => {
    const e = equipment([...some("hook", 1), ...some("skill", 2), ...some("claude_md", 1), ...some("mcp", 1), ...some("rule", 1), ...some("command", 1)]);
    expect(kinds(e.setup.columns)).toEqual([["claude_md", "rule"], ["mcp"]]);
    expect(kinds(e.skills.columns)).toEqual([["skill"], ["command", "hook"]]);
    expect(kinds(equipment(some("agent", 1)).skills.columns)).toEqual([["agent"]]);
    expect(equipment([]).setup.columns).toEqual([]);
  });
  it("one long column beside a short one: the groups share the width", () => {
    expect(equipment([...some("skill", 40), ...some("agent", 2)]).skills.stacked).toBe(true);
    expect(equipment([...some("skill", 6), ...some("agent", 2)]).skills.stacked).toBe(false);
    expect(equipment(some("skill", 40)).skills.stacked).toBe(false);
  });
});

describe("hideSecrets (#240)", () => {
  it("values of env, headers and secret names; the rest as it is", () => {
    const shown = hideSecrets(JSON.stringify({ model: "m", env: { A: "one", N: 7, E: "" }, apiKeyHelper: "two", mcpServers: { x: { command: "npx", args: ["x", "--token", "three", "--api-key=four", "https://me:five@example.com/?key=six&a=b"], headers: { X: "seven" } } } }));
    expect(shown).not.toMatch(/one|two|three|four|five|six|seven|7/);
    expect(JSON.parse(shown)).toMatchObject({ model: "m", env: { E: "" }, mcpServers: { x: { command: "npx" } } });
    expect(shown).toContain("a=b");
  });
  it("a file without secrets keeps its text; one that is no JSON is searched too", () => {
    const plain = '{ "model":  "m",\n  "permissions": { "allow": ["Bash(ls)"] } }';
    expect(hideSecrets(plain)).toBe(plain);
    const broken = '{ // note\n "env": { "SOME_VAR": "one", "x": "two" }, "token": "thr\\"ee" , "password": "four';
    expect(hideSecrets(broken)).not.toMatch(/one|thr|four/);
  });
  const SAFE: [string, string][] = [
    ["a header argument", "Authorization: Bearer hush-1"], ["a header flag", "--header=Authorization: Bearer hush-1"], ["a quoted one", `--header="X-Api-Key: hush-1 hush-2"`],
    ["a variable of docker", "-e NAME_TOKEN=hush-1"], ["in a flag", "--env=NAME_TOKEN=hush-1"], ["a permission", "Bash(API_TOKEN=hush-1 curl https://example.com)"],
    ["a header in a command", `curl -H "Authorization: Basic hush-1=="  -H 'Cookie: a="hush-2"; b=hush-3' https://example.com`], ["a nested shell", `bash -c "curl -H \"PRIVATE-TOKEN: hush-1\" x"`],
    ["a flag", "run --verbose --token hush-1 --fast"], ["a flag, quoted", `run --pat "hush-1 hush-2"`], ["a login", "curl -u me:hush-1 https://example.com"],
    ["a key", "DEPLOY_KEY=hush-1 run"], ["a flag with =", "run --api-key=hush-1"], ["a quoted value", `PASSWORD='hush-1 hush-2' run`], ["a password in a URL", "git clone https://me:hush-1@example.com/a.git"],
    ["a key in a URL", "https://example.com/?a=b&api_key=hush-1"], ["a bearer alone", "send Bearer hush-1"],
  ];
  const LISTS = [["--header", "Authorization: Bearer hush-1"], ["run", "-e", "NAME_TOKEN=hush-1"], ["--pat", "hush-1"], ["-y", "--client-secret", "hush-1"], ["-u", "me:hush-1"]];
  const around = (v: unknown) => JSON.stringify({ hooks: { Stop: [{ hooks: [{ type: "command", command: v, timeout: 5 }] }] }, permissions: { allow: [v, "Bash(ls)"] } }, null, 1);
  it.each(SAFE)("hides the secret inside a string: %s", (_, text) => {
    for (const shown of [hideSecrets(around(text)), hideSecrets(`// a note\n${around(text)}`), hideSecrets(around(text).slice(0, -12)), hideSecrets(`{ // ${text}\n}`)]) expect(shown).not.toContain("hush");
    expect(hideSecrets(`// a note\n${around(text)}`)).toContain("Bash(ls)");
  });
  it.each(LISTS.map((l) => [l]))("hides the argument after its flag: %s", (args) => {
    const json = JSON.stringify({ mcpServers: { x: { command: "npx", args } } });
    for (const shown of [hideSecrets(json), hideSecrets(`/* a note */ ${json}`), hideSecrets(json.slice(0, -3))]) { expect(shown).not.toContain("hush"); expect(shown).toContain(args[0]); }
  });
  it("with comments: whole env and headers, lower-case names too; names and the rest stay", () => {
    const shown = hideSecrets('{ // a note\n "env": { "region": "hush-1", N: 77, /* "old": "hush-2" */ "B": ["hush-3"] },\n "headers": { "x": "hush-4" }, "model": "m", "url": "https://me:hush-5@example.com",\n "deployKey": "hush-6", "on": true, }');
    expect(shown).not.toMatch(/hush|77/);
    for (const t of ["// a note", '"region"', '"B"', '"model": "m"', '"on": true', "example.com"]) expect(shown).toContain(t);
  });
  it("what only looks like a flag, an assignment or a header stays as it is", () => {
    for (const plain of ["Bash(git commit:*)", "NODE_ENV=test npm run build --workspace web", "mcp__tracker__get", "WebFetch(domain:example.com)", "echo 'done: 3 files' && ls -la"]) expect(hideSecrets(around(plain))).toBe(around(plain));
  });
});
