import { describe, expect, it } from "vitest";
import type { Pane, Tree } from "./api";
import { backTo, follow, loadMarks, paneName, revealAt, saveMarks, shownPane, toggleMark, visit } from "./nav";

const pane = (id: string, session?: string, focused = false, tab = `t-${id}`): Pane =>
  ({ pane_id: id, workspace_id: "w1", tab_id: tab, focused, agent: "claude", ...(session ? { agent_session: { kind: "id", value: session } } : {}) }) as unknown as Pane;
const tree = (...panes: Pane[]): Tree =>
  ({ workspaces: [{ workspace_id: "w1", focused: true }], tabs: panes.map((p) => ({ tab_id: p.tab_id, workspace_id: "w1", label: `tab ${p.pane_id}` })), panes, agents: [] }) as unknown as Tree;

describe("the way back", () => {
  it("remembers each session once, the last one seen on top", () => {
    let t = visit([], null, "a");
    t = visit(t, "a", "b");
    t = visit(t, "b", "c");
    expect(t).toEqual(["a", "b"]);
    expect(visit(t, "c", "a")).toEqual(["b", "c"]);
  });

  it("skips sessions that are closed", () => {
    expect(backTo(["a", "b"], [pane("a"), pane("c")], "c")).toBe("a");
    expect(backTo(["b"], [pane("c")], "c")).toBeNull();
  });
});

describe("the session on screen", () => {
  it("is the picked one, whatever the server focuses", () => {
    expect(shownPane(tree(pane("a"), pane("b", undefined, true)), "a", "b", [])).toBe("a");
  });

  it("goes to the one seen before when the picked one is closed, and stays there when the server's focus moves", () => {
    const t = tree(pane("b"), pane("c", undefined, true));
    expect(shownPane(t, "a", "a", ["b"])).toBe("b");
    expect(shownPane(tree(pane("b"), pane("c", undefined, true), pane("d")), "a", "b", [])).toBe("b");
  });

  it("is the server's focus only when nothing was seen yet", () => {
    expect(shownPane(tree(pane("a"), pane("b", undefined, true)), null, null, [])).toBe("b");
    expect(shownPane(tree(), "a", "a", [])).toBeNull();
  });

  it("is named as in the sidebar", () => {
    expect(paneName(tree(pane("a")), "a")).toBe("tab a");
    expect(paneName(tree(pane("a", undefined, false, "t"), pane("b", undefined, false, "t")), "a")).toBe("claude");
    expect(paneName(tree(), "a")).toBe("");
  });
});

describe("bookmarks", () => {
  it("are set and removed", () => {
    const panes = [pane("a", "s1")];
    const on = toggleMark([], "a", panes);
    expect(on).toEqual([{ pane: "a", session: "s1" }]);
    expect(toggleMark(on, "a", panes)).toEqual([]);
  });

  it("follow a session restored in another pane, but not its copy", () => {
    const list = [{ pane: "a", session: "s1" }];
    expect(follow(list, [pane("z", "s1")])).toEqual([{ pane: "z", session: "s1" }]);
    expect(follow(list, [pane("z", "s1"), pane("a", "s1")])).toBe(list);
  });

  it("take the new session of the same pane, and wait for one that is closed or offline", () => {
    const list = [{ pane: "a", session: "s1" }];
    expect(follow(list, [pane("a", "s2")])).toEqual([{ pane: "a", session: "s2" }]);
    expect(follow(list, [])).toBe(list);
  });

  it("survive a restart and a damaged store", () => {
    let kept: string | null = null;
    const store = { getItem: () => kept, setItem: (_: string, v: string) => { kept = v; } };
    saveMarks(store, [{ pane: "a", session: null }]);
    expect(loadMarks(store)).toEqual([{ pane: "a", session: null }]);
    kept = "{nope";
    expect(loadMarks(store)).toEqual([]);
  });
});

describe("a tab brought into the strip", () => {
  it("moves by the least: to the nearer edge, or not at all", () => {
    expect(revealAt(50, 100, 80, 300)).toBe(50);
    expect(revealAt(350, 100, 80, 300)).toBe(150);
    expect(revealAt(100, 100, 80, 300)).toBe(80);
  });
  it("shows the start of a tab wider than the strip", () => {
    expect(revealAt(200, 400, 0, 300)).toBe(200);
    expect(revealAt(200, 400, 350, 300)).toBe(200);
  });
  it("leaves a rounding difference alone", () => {
    expect(revealAt(79.4, 100, 80, 300)).toBe(80);
    expect(revealAt(280.6, 100, 80, 300)).toBe(80);
  });
});
