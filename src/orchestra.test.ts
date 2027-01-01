import { describe, expect, it } from "vitest";
import type { AgentStatus, Role, Tree } from "./api";
import { buildOrchestra, cardActive, cardShown, chainOf, chatsOf, controllerOf, loadView, matches, saveView, shortPath, stateOf, VIEW_KEY } from "./orchestra";

/** A tree of chats: `[id, status, role?]`, each alone in its tab; `shells` adds plain terminals. */
function tree(chats: [string, AgentStatus, Partial<Role>?][], shells: string[] = []): Tree {
  const t: Tree = {
    workspaces: [{ workspace_id: "w1", number: 1, label: "atlas", focused: true, pane_count: 0, tab_count: 0, active_tab_id: "", agent_status: "idle", worktree: { repo_key: "atlas", repo_name: "ATLAS", branch: "fix-1", is_linked_worktree: true } } as never],
    tabs: [], panes: [], agents: [], roles: [], orchestra: true,
  };
  for (const [id, status, role] of chats) {
    t.tabs.push({ tab_id: `t-${id}`, workspace_id: "w1", number: 1, label: id.toUpperCase(), focused: false, pane_count: 1, agent_status: status });
    t.panes.push({ pane_id: id, terminal_id: id, workspace_id: "w1", tab_id: `t-${id}`, focused: false, cwd: `/work/${id}`, agent: "deck-claude", agent_status: status } as never);
    t.agents.push({ terminal_id: id, agent: "deck-claude", agent_status: status, workspace_id: "w1", tab_id: `t-${id}`, pane_id: id, focused: false });
    t.roles!.push({ pane_id: id, main: false, ...role });
  }
  for (const id of shells) {
    t.tabs.push({ tab_id: `t-${id}`, workspace_id: "w1", number: 1, label: id, focused: false, pane_count: 1, agent_status: "unknown" });
    t.panes.push({ pane_id: id, terminal_id: id, workspace_id: "w1", tab_id: `t-${id}`, focused: false, cwd: "/", agent: null, agent_status: "unknown" } as never);
  }
  return t;
}

describe("a chat's state", () => {
  it("is its status first; FAILED only while no new turn runs", () => {
    expect(stateOf("working", true)).toBe("run");
    expect(stateOf("blocked", true)).toBe("input");
    expect(stateOf("idle", true)).toBe("failed");
    expect(stateOf("done", false)).toBe("idle");
    expect(stateOf("idle", false)).toBe("idle");
    expect(stateOf("unknown", false)).toBe("unknown");
  });
});

describe("ORCHESTRATORS", () => {
  it("counts every live chat under a MAIN once, at every level, itself excluded", () => {
    const o = buildOrchestra(tree([
      ["m", "idle", { main: true }],
      ["a", "working", { started_by: "m" }], ["b", "idle", { started_by: "m" }],
      ["a1", "blocked", { started_by: "a" }], ["a2", "idle", { started_by: "a", failed: true }],
      ["a11", "working", { started_by: "a1" }],
    ]));
    expect(o.mains).toHaveLength(1);
    const k = o.mains[0];
    expect(k.members.map((c) => c.id)).toEqual(["a", "b", "a1", "a2", "a11"]);
    expect(k.counts).toEqual({ run: 2, input: 1, failed: 1, idle: 1, unknown: 0, total: 5 });
    expect(k.problems.map((c) => c.id)).toEqual(["a1", "a2"]);
    expect(o.attention).toBe(2);
    expect(o.standalone).toEqual([]);
  });

  it("a nested MAIN keeps its owner and has its own card; the server's alarm counts a worker once", () => {
    const o = buildOrchestra(tree([
      ["m", "idle", { main: true }], ["n", "idle", { main: true, started_by: "m" }], ["w", "blocked", { started_by: "n" }],
    ]));
    expect(o.mains.map((k) => [k.id, k.members.map((c) => c.id)])).toEqual([["m", ["n", "w"]], ["n", ["w"]]]);
    expect(o.attention).toBe(1);
  });

  it("standalone: chats nobody started and not MAIN; one with workers gets a card; shells are no chats", () => {
    const o = buildOrchestra(tree([["s", "idle"], ["p", "idle"], ["pw", "working", { started_by: "p" }]], ["sh"]));
    expect(o.standalone.map((x) => [x.chat.id, x.card?.members.map((c) => c.id) ?? null])).toEqual([["s", null], ["p", ["pw"]]]);
    expect(o.mains).toEqual([]);
  });

  it("chats whose owner is gone, and a chain in a circle, go to the group without an owner", () => {
    const o = buildOrchestra(tree([
      ["lost", "blocked", { started_by: "gone" }], ["kid", "idle", { started_by: "lost" }],
      ["x", "idle", { started_by: "y" }], ["y", "idle", { started_by: "x" }],
    ]), "srv");
    expect(o.orphans?.id).toBe("orphans:srv");
    expect(o.orphans?.members.map((c) => c.id).sort()).toEqual(["kid", "lost", "x", "y"]);
    expect(o.attention).toBe(1);
    expect(o.standalone).toEqual([]);
  });

  it("does not take a role from the name: only the server's flag makes a MAIN", () => {
    const o = buildOrchestra(tree([["main", "idle"], ["MAIN-lead", "idle"]]));
    expect(o.mains).toEqual([]);
    expect(o.standalone).toHaveLength(2);
  });

  it("keeps the same pane ids apart on two servers", () => {
    const one = buildOrchestra(tree([["a|m", "idle", { main: true }], ["a|w", "blocked", { started_by: "a|m" }]]), "a");
    const two = buildOrchestra(tree([["b|m", "idle", { main: true }], ["b|w", "idle", { started_by: "b|m" }]]), "b");
    expect(one.mains[0].problems.map((c) => c.id)).toEqual(["a|w"]);
    expect(two.mains[0].problems).toEqual([]);
  });

  it("ACTIVE keeps a sleeping MAIN whose workers work or wait", () => {
    const o = buildOrchestra(tree([
      ["m", "idle", { main: true }], ["w", "idle", { started_by: "m", failed: true }],
      ["q", "idle", { main: true }], ["qw", "idle", { started_by: "q" }],
      ["f", "idle", { main: true, failed: true }],
    ]));
    expect(o.mains.map(cardActive)).toEqual([true, false, true]);
  });

  it("ACTIVE never hides a MAIN, asleep or without workers; a sleeping group without an owner goes", () => {
    const o = buildOrchestra(tree([
      ["m", "idle", { main: true }],
      ["q", "idle", { main: true }], ["qw", "idle", { started_by: "q" }],
      ["lost", "idle", { started_by: "gone" }],
    ]));
    expect(o.mains.map(cardShown)).toEqual([true, true]);
    expect(cardShown(o.orphans!)).toBe(false);
  });

  it("scales to hundreds of workers without double counting", () => {
    const chats: [string, AgentStatus, Partial<Role>?][] = [["m", "idle", { main: true }]];
    for (let i = 0; i < 500; i++) chats.push([`w${i}`, i % 3 ? "working" : "idle", { started_by: i < 10 ? "m" : `w${i % 10}` }]);
    const k = buildOrchestra(tree(chats)).mains[0];
    expect(k.counts.total).toBe(500);
    expect(new Set(k.members.map((c) => c.id)).size).toBe(500);
  });
});

describe("the way back from a worker to its MAIN (#258)", () => {
  const to = (t: Tree, id: string) => { const w = controllerOf(chatsOf(t), id); return w?.kind === "main" ? w.chat.id : w?.kind ?? null; };
  it("goes by who started whom, also between two MAINs of one name", () => {
    const t = tree([["m1", "idle", { main: true }], ["m2", "idle", { main: true }], ["a", "working", { started_by: "m1" }], ["b", "idle", { started_by: "m2" }]]);
    t.tabs.forEach((x) => { if (x.tab_id === "t-m1" || x.tab_id === "t-m2") (x as { label: string }).label = "KEEPER"; });
    expect([to(t, "a"), to(t, "b")]).toEqual(["m1", "m2"]);
  });
  it("from a nested worker leads straight to the MAIN of its group, the nearest one", () => {
    const t = tree([["top", "idle", { main: true }], ["a", "working", { started_by: "top" }], ["a1", "idle", { started_by: "a" }], ["a11", "blocked", { started_by: "a1" }],
      ["inner", "idle", { main: true, started_by: "top" }], ["i1", "working", { started_by: "inner" }]]);
    expect(["a", "a1", "a11", "i1"].map((id) => to(t, id))).toEqual(["top", "top", "top", "inner"]);
  });
  it("from each of 60 runs leads to its own MAIN", () => {
    const ids = Array.from({ length: 60 }, (_, i) => `r${i}`);
    const t = tree([["other", "idle", { main: true }], ["m", "idle", { main: true }], ...ids.map((id, i): [string, AgentStatus, Partial<Role>] => [id, i % 20 ? "working" : "idle", { started_by: i % 7 ? "m" : ids[i - 1] ?? "m" }])]);
    expect(new Set(ids.map((id) => to(t, id)))).toEqual(new Set(["m"]));
  });
  it("is not there on a MAIN, on a chat of its own and under one that is no MAIN", () => {
    const t = tree([["m", "idle", { main: true }], ["nested", "idle", { main: true, started_by: "m" }], ["solo", "idle"], ["lead", "idle"], ["w", "idle", { started_by: "lead" }]], ["sh"]);
    expect(["m", "nested", "solo", "lead", "w", "sh", "nowhere"].map((id) => to(t, id))).toEqual([null, null, null, null, null, null, null]);
  });
  it("leads nowhere while the MAIN is not open, never to another one, and back once it is", () => {
    const rows: [string, AgentStatus, Partial<Role>?][] = [["other", "idle", { main: true }], ["a", "idle", { started_by: "m" }], ["a1", "idle", { started_by: "a" }]];
    expect(["a", "a1"].map((id) => to(tree(rows), id))).toEqual(["gone", "gone"]);
    expect(to(tree([...rows, ["m", "idle", { main: true }]]), "a1")).toBe("m");
    expect(to(tree([["x", "idle", { started_by: "y" }], ["y", "idle", { started_by: "x" }]]), "x")).toBe("gone");
  });
});

describe("what a cell and a problem row say", () => {
  const chats = chatsOf(tree([["m", "idle", { main: true }], ["a", "idle", { started_by: "m" }], ["b", "blocked", { started_by: "a" }]]));
  const b = chats.get("b")!;
  it("names the owners above it, top first", () => expect(chainOf(chats, b)).toEqual(["M", "A"]));
  it("a short path: repository / name", () => expect(shortPath(b)).toBe("ATLAS / B"));
  it("search finds by name, repository, branch or folder", () => {
    expect(["b", "atlas", "fix-1", "/work/b", ""].map((q) => matches(b, q))).toEqual([true, true, true, true, true]);
    expect(matches(b, "zzz")).toBe(false);
  });
});

describe("RUNS view", () => {
  it("starts on REPOSITORIES and keeps the last pick", () => {
    const m = new Map<string, string>();
    const s = { getItem: (k: string) => m.get(k) ?? null, setItem: (k: string, v: string) => void m.set(k, v) };
    expect(loadView(s)).toBe("repositories");
    saveView(s, "orchestrators");
    expect(m.get(VIEW_KEY)).toBe("orchestrators");
    expect(loadView(s)).toBe("orchestrators");
    expect(loadView(undefined)).toBe("repositories");
  });
});
