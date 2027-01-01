import { describe, expect, it } from "vitest";
import { actionsOf, bulkPick, elsewhereOf, nextAction, baseAfter, comparedBefore, expectedOf, clientUse, pairRepos, scopeRows, skipChange, diffLines, relined, tellApart, briefName, filterRows, foldDiff, groupRows, planOf, textsOf, type SyncRow } from "./harness-sync";

const row = (id: string, status: SyncRow["status"], action: SyncRow["action"], here: string | null, there: string | null): SyncRow => {
  const [kind, name] = [id.split("/")[0], id.slice(id.indexOf("/") + 1)];
  return { id, kind, name, description: null, here, there, base: null, here_mtime_ms: 0, there_mtime_ms: 0, status, action };
};

describe("harness sync", () => {
  const rows = [
    row("skill/review", "same", "none", "a", "a"),
    row("skill/pr", "here", "push", "n", "o"),
    row("hook/Stop", "there", "pull", "o", "n"),
    row("skill/old", "delhere", "delete_there", null, "o"),
    row("mcp/gh", "conflict", "none", "x", "y"),
    row("agent/tester", "newthere", "pull", null, "t"),
  ];

  it("plans the default actions and the picks", () => {
    expect(planOf(rows, {})).toEqual({ push: ["skill/pr"], pull: ["hook/Stop", "agent/tester"], deleteHere: [], deleteThere: ["skill/old"] });
    const picked = { "mcp/gh": "pull" as const, "skill/pr": "none" as const };
    expect(planOf(rows, picked)).toEqual({ push: [], pull: ["hook/Stop", "mcp/gh", "agent/tester"], deleteHere: [], deleteThere: ["skill/old"] });
  });

  it("records what matches afterwards and forgets what is gone", () => {
    const plan = planOf(rows, { "mcp/gh": "push" });
    expect(baseAfter(rows, plan, { "skill/pr": "n" })).toEqual({
      "skill/review": "a", "skill/pr": "n", "mcp/gh": "x", "hook/Stop": "n", "agent/tester": "t", "skill/old": null,
    });
  });

  it("tells each machine what it had, for every action", () => {
    const all = [...rows, row("rule/gone", "delthere", "delete_here", "o", null), row("skill/new", "newhere", "push", "n", null)];
    expect(expectedOf(all, planOf(all, { "mcp/gh": "push" }))).toEqual({
      push: { "skill/pr": "o", "mcp/gh": "y", "skill/new": null },
      pull: { "hook/Stop": "o", "agent/tester": null },
      deleteHere: { "rule/gone": "o" },
      deleteThere: { "skill/old": "o" },
    });
    expect(comparedBefore(new Error("the server refused deck.harness.sync.put: changed since the comparison: skill/pr; nothing was written"))).toBe(true);
    expect(comparedBefore("link down")).toBe(false);
  });

  it("offers the default first", () => {
    expect(actionsOf("here", "PC", "NODE")[0]).toEqual({ value: "push", label: "→ TO NODE" });
    expect(actionsOf("conflict", "PC", "NODE")[0].value).toBe("none");
    expect(actionsOf("same", "PC", "NODE")).toEqual([]);
  });

  it("groups by kind with problems first and filters", () => {
    const g = groupRows(rows);
    expect(g.map((x) => x.kind)).toEqual(["mcp", "skill", "agent", "hook"]);
    expect(g[1].rows.map((r) => r.name)).toEqual(["pr", "old", "review"]);
    expect(filterRows(rows, "same", "").map((r) => r.id)).toEqual(["skill/review"]);
    expect(filterRows(rows, null, "STOP").map((r) => r.id)).toEqual(["hook/Stop"]);
  });

  it("diffs lines and folds long unchanged runs", () => {
    expect(diffLines("a\nb\nc", "a\nB\nc")).toEqual([{ t: "same", s: "a" }, { t: "del", s: "b" }, { t: "add", s: "B" }, { t: "same", s: "c" }]);
    const long = Array.from({ length: 20 }, (_, i) => `l${i}`);
    const folded = foldDiff(diffLines(long.join("\n"), [...long.slice(0, 19), "x"].join("\n")), 2);
    expect(folded[0]).toEqual({ t: "fold", n: 17 });
  });

  it("reads contents as texts", () => {
    expect(textsOf({ files: { "SKILL.md": btoa("hi\r\nthere") } })).toEqual({ "SKILL.md": "hi\nthere" });
    expect(textsOf({ json: { a: 1 } })).toEqual({ json: '{\n  "a": 1\n}' });
    expect(textsOf(null)).toEqual({});
  });

  it("pairs repositories by key and splits rows by harness", () => {
    const p = pairRepos(
      [{ key: "deck", name: "Deck", root: "C:/w/deck" }, { key: "mine", name: "mine", root: "C:/w/mine" }, { key: "bad key", name: "x", root: "/x" }],
      [{ key: "deck", name: "deck", root: "/home/u/deck" }, { key: "theirs", name: "theirs", root: "/t" }],
    );
    expect(p.shared).toEqual([{ key: "deck", name: "Deck", left: "C:/w/deck", right: "/home/u/deck" }]);
    expect(p.onlyLeft.map((r) => r.key)).toEqual(["mine"]);
    expect(p.onlyRight.map((r) => r.key)).toEqual(["theirs"]);
    const rs = [{ ...row("skill/a", "same", "none", "a", "a"), scope: "" }, { ...row("skill/b", "here", "push", "b", "c"), id: "@deck:skill/b", scope: "deck" }];
    expect(scopeRows(rs, p.shared).map((g) => [g.scope, g.rows.length])).toEqual([["", 1], ["deck", 1]]);
  });

  it("knows which client can use what", () => {
    expect(clientUse("", "agent", "x")).toEqual({ claude: "source", codex: null, copilot: "~/.copilot/agents/*.agent.md", gemini: null });
    expect(clientUse("deck", "hook", "Stop").codex).toBeNull();
    expect(clientUse("deck", "instructions", ".claude/CLAUDE.md").gemini).toBeNull();
    expect(clientUse("", "codex-prompt", "fix")).toEqual({ claude: null, codex: "its own file", copilot: null, gemini: null });
  });

  it("toggles between sync and skip, and sets a whole group", () => {
    expect(nextAction("newhere", "push")).toBe("none");
    expect(nextAction("newhere", "none")).toBe("push");
    expect(nextAction("conflict", "none")).toBe("push");
    expect(nextAction("conflict", "pull")).toBe("none");
    expect(bulkPick(rows, false)).toEqual({ "skill/pr": "none", "hook/Stop": "none", "skill/old": "none", "agent/tester": "none" });
    expect(bulkPick(rows, true)["skill/old"]).toBe("delete_there");
    expect(bulkPick(rows, true)["mcp/gh"]).toBeUndefined();
    expect(skipChange({ "skill/pr": "none", "hook/Stop": "pull" })).toEqual({ skip: ["skill/pr"], unskip: ["hook/Stop"] });
  });

  it("finds a new object the other machine already has under another id", () => {
    const o = (id: string, hash: string, scope = "") => ({ id, scope, kind: id.replace(/^@[^:]+:/, "").split("/")[0], name: id.slice(id.lastIndexOf("/") + 1), hash, mtime_ms: 0 });
    const nr = [row("skill/sql", "newhere", "push", "h1", null), row("skill/pr", "newhere", "push", "h2", null), row("skill/x", "newhere", "push", "h3", null)];
    const right = [o("@team:skill/sql", "h1", "team"), o("@team:skill/PR", "zz", "team"), o("skill/old-name", "h3")];
    expect(elsewhereOf(nr, [], right)).toEqual({
      "skill/sql": { id: "@team:skill/sql", scope: "team", name: "sql", same: true },
      "skill/pr": { id: "@team:skill/PR", scope: "team", name: "PR", same: false },
      "skill/x": { id: "skill/old-name", scope: "", name: "old-name", same: true },
    });
  });
});

describe("relined (#251)", () => {
  it("the same difference in the words that may be shown, line for line", () => {
    const a = "x\nK=1\ny\nz", b = "x\nK=2\nw\nz\nn";
    const m = (s: string) => s.replace(/K=\d/, "K=*");
    expect(relined(diffLines(a, b), m(a), m(b)).map((l) => l.t[0] + l.s)).toEqual(["sx", "dK=*", "dy", "aK=*", "aw", "sz", "an"]);
    expect(relined(diffLines("", "K=1"), "", "K=*")).toEqual([{ t: "add", s: "K=*" }]);
  });
});

describe("tellApart (#250)", () => {
  const two = (a: string, b: string) => tellApart({ id: "node/a", name: a }, { id: "node/b", name: b });
  it("keeps the word that differs", () => {
    expect(two("cluster-north-build-01", "cluster-north-release-02").map((n) => [n.head, n.tail, briefName(n)])).toEqual([["CLUSTER-NORTH-", "BUILD-01", "…BUILD-01"], ["CLUSTER-NORTH-", "RELEASE-02", "…RELEASE-02"]]);
    expect(two("deck · try", "deck @ box").map((n) => n.tail)).toEqual(["· TRY", "@ BOX"]);
    expect(two("nodewithoutanyseparator1", "nodewithoutanyseparator2").map((n) => n.tail)).toEqual(["EPARATOR1", "EPARATOR2"]);
  });
  it("one name inside the other, names of their own, equal names", () => {
    expect(two("build-node", "build-node-2").map(briefName)).toEqual(["…NODE", "…NODE-2"]);
    expect(two("PC", "remote").map((n) => [n.head, briefName(n)])).toEqual([["", "PC"], ["", "REMOTE"]]);
    expect(two("Box", "box ").map((n) => n.full)).toEqual(["BOX · NODE/A", "BOX · NODE/B"]);
    for (const [a, b] of [["x", "x"], ["build-node", "build-node"], ["a-b", "a-b-c"], ["same-", "same"]]) { const [l, r] = two(a, b).map(briefName); expect(l).not.toBe(r); }
  });
});
