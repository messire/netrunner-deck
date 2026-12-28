import { describe, expect, it } from "vitest";
import type { Agent, Pane, Tab, Tree, Workspace } from "./api";
import { buildForest, buildTree, contains, crewOf, sessionsOf, leadOf, ownersOf, ctxPct, firstPane, isActive, loadFolded, loadMode, loadNodeModes, loadOpen, nextMode, rollup, saveMode, saveNodeModes, saveOpen, spaces, toggleFolded, waiting, workersStatus } from "./tree";

const ws = (id: string, label: string, extra: Partial<Workspace> = {}): Workspace => ({
  workspace_id: id, number: 1, label, focused: false, pane_count: 1, tab_count: 1, active_tab_id: `${id}:t1`, agent_status: "idle", ...extra,
});
const tab = (id: string, workspace_id: string, label: string, extra: Partial<Tab> = {}): Tab => ({
  tab_id: id, workspace_id, number: 1, label, focused: false, pane_count: 1, agent_status: "idle", ...extra,
});
const pane = (id: string, workspace_id: string, tab_id: string, extra: Partial<Pane> = {}): Pane => ({
  pane_id: id, terminal_id: `term-${id}`, workspace_id, tab_id, focused: false, agent_status: "unknown", ...extra,
});
const agent = (p: Pane, extra: Partial<Agent> = {}): Agent => ({
  terminal_id: p.terminal_id, agent: "claude", agent_status: "idle", workspace_id: p.workspace_id, tab_id: p.tab_id, pane_id: p.pane_id, focused: false, ...extra,
});

const atlas = { repo_key: "\\\\?\\C:\\Atlas\\.git", repo_name: "Atlas" };

/** Two repos, one standalone space, one split tab with a shell pane. */
function fixture(): Tree {
  const p1 = pane("w1:p1", "w1", "w1:t1", { agent: "claude", focused: true });
  const p2 = pane("w1:p2", "w1", "w1:t2", { agent: "codex" });
  const p3 = pane("w1:p3", "w1", "w1:t2", { title: "pwsh" });
  const p4 = pane("w2:p1", "w2", "w2:t1", { agent: "claude" });
  const p5 = pane("w3:p1", "w3", "w3:t1", { agent: "claude" });
  const p6 = pane("w4:p1", "w4", "w4:t1", { title: "pwsh" });
  return {
    workspaces: [
      ws("w1", "Atlas", { worktree: { ...atlas, is_linked_worktree: false }, agent_status: "working", tab_count: 2 }),
      ws("w2", "search-v2", { worktree: { ...atlas, is_linked_worktree: true }, agent_status: "blocked" }),
      ws("w3", "Tools", { worktree: { repo_key: "tools", repo_name: "Atlas-Tools", is_linked_worktree: false } }),
      ws("w4", "scratch"),
    ],
    tabs: [
      tab("w1:t1", "w1", "Atlas", { agent_status: "working", focused: true }),
      tab("w1:t2", "w1", "review", { pane_count: 2 }),
      tab("w2:t1", "w2", "main", { agent_status: "blocked" }),
      tab("w3:t1", "w3", "1"),
      tab("w4:t1", "w4", "1"),
    ],
    panes: [p1, p2, p3, p4, p5, p6],
    agents: [
      agent(p1, { agent_status: "working", tokens: { ctx: "42" } }),
      agent(p2, { agent: "codex", display_agent: "Codex" }),
      agent(p4, { agent_status: "blocked" }),
      agent(p5, { name: "triage" }),
    ],
  };
}

describe("buildTree", () => {
  it("groups worktree spaces under their repo and keeps plain spaces at the root, in server order", () => {
    const roots = buildTree(fixture());
    expect(roots.map((r) => (r.kind === "repo" ? `repo:${r.label}` : `space:${r.workspace.label}`)))
      .toEqual(["repo:Atlas", "repo:Atlas-Tools", "space:scratch"]);
    expect(spaces(roots).map((s) => s.workspace.label)).toEqual(["Atlas", "search-v2", "Tools", "scratch"]);
  });

  it("marks the primary checkout as root and linked worktrees as linked", () => {
    const [atlas] = buildTree(fixture());
    if (atlas.kind !== "repo") throw new Error("expected repo");
    expect(atlas.spaces.map((s) => [s.root, s.linked])).toEqual([[true, false], [false, true]]);
  });

  it("collapses a one-pane tab into a session and keeps split tabs nested", () => {
    const [atlas] = buildTree(fixture());
    if (atlas.kind !== "repo") throw new Error("expected repo");
    const [t1, t2] = atlas.spaces[0].tabs;
    expect(t1.single?.id).toBe("w1:p1");
    expect(t2.single).toBeNull();
    expect(t2.sessions.map((s) => [s.label, s.agentKind, s.status])).toEqual([["Codex", "Codex", "idle"], ["pwsh", null, "unknown"]]);
  });

  it("counts agents (not shells) per space and repo and rolls repo status up from spaces", () => {
    const roots = buildTree(fixture());
    const atlas = roots[0];
    if (atlas.kind !== "repo") throw new Error("expected repo");
    expect(atlas.spaces.map((s) => s.agents)).toEqual([2, 1]);
    expect(atlas.agents).toBe(3);
    expect(atlas.status).toBe("blocked");
    const scratch = roots[2];
    expect(scratch.kind === "space" && scratch.agents).toBe(0);
  });

  it("prefers the agent's own name for a session label", () => {
    const roots = buildTree(fixture());
    const ir = roots[1];
    if (ir.kind !== "repo") throw new Error("expected repo");
    expect(ir.spaces[0].tabs[0].single?.label).toBe("triage");
  });

  it("returns nothing without a tree", () => {
    expect(buildTree(undefined)).toEqual([]);
  });
});

describe("rollup", () => {
  it("picks the most urgent status and falls back to unknown", () => {
    expect(rollup(["idle", "working", "done"])).toBe("working");
    expect(rollup(["idle", "blocked", "working"])).toBe("blocked");
    expect(rollup([])).toBe("unknown");
    expect(rollup(["unknown", "done"])).toBe("done");
  });
});

describe("contains / isActive / firstPane", () => {
  it("finds a pane at any depth", () => {
    const roots = buildTree(fixture());
    expect(contains(roots[0], "w1:p3")).toBe(true);
    expect(contains(roots[1], "w1:p3")).toBe(false);
    expect(contains(roots[0], null)).toBe(false);
  });

  it("calls a node active when a session in it is working or waiting", () => {
    const roots = buildTree(fixture());
    expect(roots.map(isActive)).toEqual([true, false, false]);
    const atlas = roots[0];
    if (atlas.kind !== "repo") throw new Error("expected repo");
    expect(atlas.spaces.map(isActive)).toEqual([true, true]);
    expect(atlas.spaces[0].tabs.map(isActive)).toEqual([true, false]);
  });

  it("picks the focused pane first, else the first pane", () => {
    const roots = buildTree(fixture());
    expect(firstPane(roots[0])?.pane_id).toBe("w1:p1");
    expect(firstPane(roots[1])?.pane_id).toBe("w3:p1");
    const atlas = roots[0];
    if (atlas.kind !== "repo") throw new Error("expected repo");
    expect(firstPane(atlas.spaces[0].tabs[1])?.pane_id).toBe("w1:p2");
  });
});

describe("waiting", () => {
  it("lists blocked sessions with a repo / space / tab path", () => {
    const w = waiting(buildTree(fixture()));
    expect(w.map((x) => [x.session.id, x.path])).toEqual([["w2:p1", "Atlas / search-v2 / main"]]);
  });

  it("drops repeated names (root space = repo, tab = space) and adds the session for split tabs", () => {
    const t = fixture();
    t.agents = t.agents.map((a) => (a.pane_id === "w1:p1" || a.pane_id === "w1:p2" ? { ...a, agent_status: "blocked" } : a));
    const w = waiting(buildTree(t));
    expect(w.map((x) => x.path)).toEqual(["Atlas", "Atlas / review / Codex", "Atlas / search-v2 / main"]);
  });
});

describe("ctxPct / open state", () => {
  it("parses the ctx token or returns null", () => {
    expect(ctxPct({ ctx: "42" })).toBe(42);
    expect(ctxPct({ ctx: "n/a" })).toBeNull();
    expect(ctxPct(undefined)).toBeNull();
  });

  it("round-trips open overrides through storage and survives garbage", () => {
    const store = new Map<string, string>();
    const storage = { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => { store.set(k, v); } };
    saveOpen(storage, { "repo:x": false, "w1": true });
    expect(loadOpen(storage)).toEqual({ "repo:x": false, "w1": true });
    store.set("deck.tree.open", "{not json");
    expect(loadOpen(storage)).toEqual({});
    expect(loadOpen(undefined)).toEqual({});
  });
});

describe("SESSIONS mode", () => {
  it("cycles closed → active → all and is remembered", () => {
    expect(nextMode("closed")).toBe("active");
    expect(nextMode("active")).toBe("all");
    expect(nextMode("all")).toBe("closed");
    const mem = new Map<string, string>();
    const st = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, v) };
    expect(loadMode(st)).toBe("all");
    saveMode(st, "active");
    expect(loadMode(st)).toBe("active");
    mem.set("deck.tree.mode", "junk");
    expect(loadMode(st)).toBe("all");
  });
});

describe("per-node mode", () => {
  it("is remembered per repository / worktree and drops junk", () => {
    const mem = new Map<string, string>();
    const st = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, v) };
    expect(loadNodeModes(st)).toEqual({});
    saveNodeModes(st, { "repo:x": "closed", w1: "active" });
    expect(loadNodeModes(st)).toEqual({ "repo:x": "closed", w1: "active" });
    mem.set("deck.tree.nodeMode", JSON.stringify({ a: "all", b: "junk" }));
    expect(loadNodeModes(st)).toEqual({ a: "all" });
    mem.set("deck.tree.nodeMode", "{not json");
    expect(loadNodeModes(st)).toEqual({});
  });
});

describe("server sections fold", () => {
  it("are remembered per server and survive bad storage", () => {
    const mem = new Map<string, string>();
    const st = { getItem: (k: string) => mem.get(k) ?? null, setItem: (k: string, v: string) => void mem.set(k, v) };
    let f = loadFolded(st);
    expect(f).toEqual({});
    f = toggleFolded(st, f, "herdr");
    expect(loadFolded(st)).toEqual({ herdr: true });
    f = toggleFolded(st, f, "deck@vm");
    f = toggleFolded(st, f, "herdr");
    expect(loadFolded(st)).toEqual({ "deck@vm": true });
    mem.set("deck.srv.folded", "not json");
    expect(loadFolded(st)).toEqual({});
    expect(loadFolded(undefined)).toEqual({});
  });
});

describe("orchestrators", () => {
  /** One space: a MAIN (p1), its two workers (p2, p3), a worker of p2 (p4) and a plain session (p5), each in its own tab. */
  function crew(roles: Tree["roles"]): Tree {
    const ids = [1, 2, 3, 4, 5];
    const panes = ids.map((n) => pane(`w1:p${n}`, "w1", `w1:t${n}`, { agent: "claude" }));
    return {
      workspaces: [ws("w1", "Atlas", { tab_count: 5 })],
      tabs: ids.map((n) => tab(`w1:t${n}`, "w1", ["lead", "api", "ui", "probe", "solo"][n - 1])),
      panes,
      agents: panes.map((p, i) => agent(p, { agent_status: i === 3 ? "blocked" : i === 2 ? "working" : "idle" })),
      roles,
    };
  }
  const roles = [
    { pane_id: "w1:p1", main: true },
    { pane_id: "w1:p2", main: false, started_by: "w1:p1" },
    { pane_id: "w1:p3", main: false, started_by: "w1:p1" },
    { pane_id: "w1:p4", main: false, started_by: "w1:p2" },
    { pane_id: "w1:p5", main: false },
  ];
  const tabsOf = (f: { roots: ReturnType<typeof buildTree> }) => spaces(f.roots)[0].tabs.map((tb) => tb.tab.label);

  it("leaves the tree as it was for a server that reports no roles", () => {
    const f = buildForest(crew(undefined));
    expect(f.mains).toEqual([]);
    expect(tabsOf(f)).toEqual(["lead", "api", "ui", "probe", "solo"]);
    expect(spaces(f.roots)[0].tabs.every((tb) => tb.single?.main === null && tb.single.workers.length === 0)).toBe(true);
  });

  it("takes MAIN out of the tree and nests workers under the session that started them", () => {
    const f = buildForest(crew(roles));
    expect(f.mains.map((m) => m.id)).toEqual(["w1:p1"]);
    expect(f.mains[0].workers.map((w) => [w.id, w.owner])).toEqual([["w1:p2", "w1:p1"], ["w1:p3", "w1:p1"]]);
    expect(f.mains[0].workers[0].workers.map((w) => w.id)).toEqual(["w1:p4"]);
    expect(tabsOf(f)).toEqual(["solo"]);
    expect(spaces(f.roots)[0].agents).toBe(1);
  });

  it("nests workers under a plain session too, which stays in the tree", () => {
    const f = buildForest(crew(roles.map((r) => (r.pane_id === "w1:p1" ? { ...r, main: false } : r))));
    expect(f.mains).toEqual([]);
    expect(tabsOf(f)).toEqual(["lead", "solo"]);
    const lead = spaces(f.roots)[0].tabs[0].single!;
    expect(lead.workers.map((w) => w.id)).toEqual(["w1:p2", "w1:p3"]);
    expect(contains(f.roots[0], "w1:p4")).toBe(true);
    expect(isActive(f.roots[0])).toBe(true);
  });

  it("shows a worker on its own once its owner is closed, and drops a closed worker", () => {
    const t = crew(roles);
    const gone = (id: string): Tree => ({ ...t, panes: t.panes.filter((p) => p.pane_id !== id), agents: t.agents.filter((a) => a.pane_id !== id), roles: t.roles!.filter((r) => r.pane_id !== id) });
    const noOwner = buildForest(gone("w1:p2"));
    expect(tabsOf(noOwner)).toEqual(["probe", "solo"]);
    expect(noOwner.mains[0].workers.map((w) => w.id)).toEqual(["w1:p3"]);
    const noWorker = buildForest(gone("w1:p4"));
    expect(noWorker.mains[0].workers[0].workers).toEqual([]);
  });

  it("a MAIN started by another session is in the MAIN group, not under it", () => {
    const f = buildForest(crew(roles.map((r) => (r.pane_id === "w1:p2" ? { ...r, main: true } : r))));
    expect(f.mains.map((m) => m.id)).toEqual(["w1:p1", "w1:p2"]);
    expect(f.mains[0].workers.map((w) => w.id)).toEqual(["w1:p3"]);
    expect(f.mains[1].workers.map((w) => w.id)).toEqual(["w1:p4"]);
  });

  it("keeps every session when owners point at each other", () => {
    const loop = [
      { pane_id: "w1:p1", main: false, started_by: "w1:p2" },
      { pane_id: "w1:p2", main: false, started_by: "w1:p1" },
      { pane_id: "w1:p3", main: false, started_by: "w1:p3" },
    ];
    const f = buildForest(crew(loop));
    const seen = spaces(f.roots)[0].tabs.flatMap((tb) => tb.sessions.flatMap((s) => [s, ...s.workers.flatMap((w) => [w, ...w.workers])])).map((s) => s.id).sort();
    expect(seen).toEqual(["w1:p1", "w1:p2", "w1:p3", "w1:p4", "w1:p5"]);
  });

  it("knows who is at the top of a worker's chain and who is under a session", () => {
    const f = buildForest(crew(roles));
    const owners = ownersOf(f);
    expect(leadOf(owners, "w1:p4")).toBe("w1:p1");
    expect(leadOf(owners, "w1:p1")).toBe("w1:p1");
    expect(leadOf(owners, "w1:p5")).toBe("w1:p5");
    expect(crewOf(sessionsOf(f), "w1:p1").map((s) => s.id)).toEqual(["w1:p2", "w1:p4", "w1:p3"]);
    expect(crewOf(sessionsOf(f), "w1:p2").map((s) => s.id)).toEqual(["w1:p4"]);
    expect(crewOf(sessionsOf(f), "w1:p5")).toEqual([]);
    expect(crewOf(sessionsOf(buildForest(crew(undefined))), "w1:p1")).toEqual([]);
  });

  it("rolls the workers' status up and lists a blocked worker as waiting, after its owner", () => {
    const f = buildForest(crew(roles));
    expect(workersStatus(f.mains[0])).toBe("blocked");
    expect(workersStatus(f.mains[0].workers[1])).toBe("unknown");
    expect(waiting(f.roots, f.mains).map((w) => [w.session.id, w.path])).toEqual([["w1:p4", "lead / api / probe"]]);
    expect(waiting(f.roots)).toEqual([]);
  });

  it("REPOSITORIES (nest: false): every session at its own place, MAIN still flagged", () => {
    const f = buildForest(crew(roles), { nest: false });
    expect(f.mains).toEqual([]);
    const placed = spaces(f.roots).flatMap((sp) => sp.tabs.flatMap((tb) => tb.sessions));
    expect(placed.map((s) => s.id).sort()).toEqual(["w1:p1", "w1:p2", "w1:p3", "w1:p4", "w1:p5"]);
    expect(placed.every((s) => s.workers.length === 0 && s.owner === null)).toBe(true);
    expect(placed.find((s) => s.id === "w1:p1")?.main).toBe(true);
    expect(waiting(f.roots).map((w) => w.session.id)).toEqual(["w1:p4"]);
  });
});
