import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import type { Pane, Tree } from "./api";
import { backTo, follow, loadMarks, paneName, revealAt, saveMarks, shownPane, toggleMark, visit, type Bookmark } from "./nav";
import { chatsOf } from "./orchestra";
import { buildForest, indexTree } from "./tree";

const pane = (id: string, session?: string, focused = false, tab = `t-${id}`): Pane =>
  ({ pane_id: id, workspace_id: "w1", tab_id: tab, focused, agent: "claude", ...(session ? { agent_session: { kind: "id", value: session } } : {}) }) as unknown as Pane;
const tree = (...panes: Pane[]): Tree =>
  ({ workspaces: [{ workspace_id: "w1", focused: true }], tabs: panes.map((p) => ({ tab_id: p.tab_id, workspace_id: "w1", label: `tab ${p.pane_id}` })), panes, agents: [] }) as unknown as Tree;
const ix = (...panes: Pane[]) => indexTree(tree(...panes));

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
    expect(paneName(ix(pane("a")), "a")).toBe("tab a");
    expect(paneName(ix(pane("a", undefined, false, "t"), pane("b", undefined, false, "t")), "a")).toBe("claude");
    expect(paneName(ix(), "a")).toBe("");
  });
});

describe("bookmarks", () => {
  it("are set and removed", () => {
    const panes = ix(pane("a", "s1"));
    const on = toggleMark([], "a", panes);
    expect(on).toEqual([{ pane: "a", session: "s1", name: "tab a" }]);
    expect(toggleMark(on, "a", panes)).toEqual([]);
  });

  it("follow a session restored in another pane, but not its copy", () => {
    const list = [{ pane: "a", session: "s1", name: "tab a" }];
    expect(follow(list, ix(pane("z", "s1")))).toEqual([{ pane: "z", session: "s1", name: "tab z" }]);
    expect(follow(list, ix(pane("z", "s1"), pane("a", "s1")))).toBe(list);
  });

  it("take the new session of the same pane, and wait for one that is closed or offline", () => {
    const list = [{ pane: "a", session: "s1", name: "tab a" }];
    expect(follow(list, ix(pane("a", "s2")))).toEqual([{ pane: "a", session: "s2", name: "tab a" }]);
    expect(follow(list, ix())).toBe(list);
  });

  it("go to the first copy when their own pane is gone, on any server", () => {
    const list = [{ pane: "x|a", session: "s1" }, { pane: "y|a", session: "s2" }];
    expect(follow(list, ix(pane("x|b", "s1"), pane("y|b", "s2"), pane("x|c", "s1"), pane("y|a")))).toEqual([{ pane: "x|b", session: "s1", name: "tab x|b" }, { pane: "y|b", session: "s2", name: "tab y|b" }]);
  });

  it("keep their order, and are one when they meet in a pane; others keep their objects", () => {
    const list: Bookmark[] = [{ pane: "c", session: "s3" }, { pane: "a", session: "s1" }, { pane: "z", session: "s1" }, { pane: "b", session: null }].map((b) => ({ ...b, name: `tab ${b.pane}` }));
    const next = follow(list, ix(pane("a", "s1"), pane("b"), pane("c", "s3")));
    expect(next.map((b) => b.pane)).toEqual(["c", "a", "b"]);
    expect([next[0], next[1], next[2]].map((b) => list.includes(b))).toEqual([true, true, true]);
    expect(follow(next, ix(pane("a", "s1"), pane("b"), pane("c", "s3")))).toBe(next);
  });

  it("of one server wait while it is offline; the others move on", () => {
    const list = [{ pane: "x|a", session: "s1" }, { pane: "y|a", session: "s2" }];
    expect(follow(list, ix(pane("y|b", "s2")))).toEqual([list[0], { pane: "y|b", session: "s2", name: "tab y|b" }]);
  });

  it("of a closed session is kept for 30 days from when that was seen, and is itself again when the session is restored (#113)", () => {
    const list = [{ pane: "x|a", session: "s1", name: "report" }, { pane: "y|a", session: "s2", name: "other" }];
    const DAY = 86_400_000, only = (id: string) => (s: string) => s === id;
    // y is offline: nobody knows what is closed there.
    const shut = follow(list, ix(), only("x"), 1000);
    expect(shut).toEqual([{ ...list[0], closed: 1000 }, list[1]]);
    expect(follow(shut, ix(), only("x"), 1000 + 30 * DAY)).toBe(shut);
    expect(follow(shut, ix(), only("x"), 1001 + 30 * DAY)).toEqual([list[1]]);
    // Its server is offline by then: it may have been restored there.
    expect(follow(shut, ix(), only("y"), 1001 + 30 * DAY)[0]).toBe(shut[0]);
    // Restored in another pane; closed again, its time begins anew.
    const back = follow(shut, ix(pane("x|b", "s1")), only("x"), 5000);
    expect(back[0]).toEqual({ pane: "x|b", session: "s1", name: "tab x|b" });
    expect(follow(back, ix(), only("x"), 9000)[0].closed).toBe(9000);
    // Taken off by hand.
    expect(toggleMark(shut, "x|a", ix())).toEqual([list[1]]);
  });

  it("survive a restart and a damaged store", () => {
    let kept: string | null = null;
    const store = { getItem: () => kept, setItem: (_: string, v: string) => { kept = v; } };
    saveMarks(store, [{ pane: "a", session: null }]);
    expect(loadMarks(store)).toEqual([{ pane: "a", session: null }]);
    const closed = [{ pane: "a", session: "s1", name: "report", closed: 1000 }];
    saveMarks(store, closed);
    expect(loadMarks(store)).toEqual(closed);
    kept = "{nope";
    expect(loadMarks(store)).toEqual([]);
  });
});

describe("a session's name", () => {
  const split = (): Tree => {
    const t = tree(pane("a"), pane("b", undefined, false, "t"), { ...pane("c", undefined, false, "t"), agent: null, title: "pwsh" } as never);
    t.agents = [{ pane_id: "b", name: "review" }, { pane_id: "b", name: "a second record" }] as never;
    return t;
  };
  it("is the same in bookmarks, the matrix and the tree: the tab's when alone in it, else its own", () => {
    const t = split();
    const names = ["a", "b", "c"].map((id) => paneName(indexTree(t), id));
    expect(names).toEqual(["tab a", "review", "pwsh"]);
    expect([...chatsOf(t).values()].map((c) => c.label)).toEqual(names.slice(0, 2)); // a shell is no chat
    expect(buildForest(t).roots.flatMap((r) => (r.kind === "space" ? r.tabs : [])).flatMap((x) => x.sessions).map((s) => s.row)).toEqual(expect.arrayContaining(names));
  });
  it("is the same one in CONSTRUCTS, the list of MAINs and MAKE MAIN's retry (#112)", () => {
    const app = readFileSync(new URL("./App.tsx", import.meta.url), "utf8");
    for (const place of [/const name = paneName\(/, /chatName: .*paneName\(/, /const mainChats = [^;]*paneName\(/]) expect(app).toMatch(place);
    // A tab's label is not a session's name: App never takes it for one.
    expect(app).not.toMatch(/tabs\b[^;\n]*\)\??\.label|\btab\??\.label/);
    // Two sessions of one split tab have two names.
    const t = split();
    expect(["b", "c"].map((id) => paneName(indexTree(t), id))).toEqual(["review", "pwsh"]);
  });
  it("follows a new label: each tree has its own index", () => {
    const t = tree(pane("a"));
    const next = { ...t, tabs: [{ ...t.tabs[0], label: "renamed" }] };
    expect([t, next].map((x) => paneName(indexTree(x), "a"))).toEqual(["tab a", "renamed"]);
  });
  it("goes from the tab's to its own when the tab is split", () => {
    expect([ix(pane("a", undefined, false, "t")), ix(pane("a", undefined, false, "t"), pane("b", undefined, false, "t"))].map((x) => paneName(x, "a"))).toEqual(["tab a", "claude"]);
  });
});

describe("cost over one tree (#104)", () => {
  /** Reads of panes, tabs and agents: one index, every bookmark, every name, the chats. */
  const reads = (n: number, moved: boolean) => {
    let ids = 0, all = 0;
    const counted = <T extends object>(x: T): T => new Proxy(x, { get(o, k) { all++; if (k === "pane_id") ids++; return Reflect.get(o, k); } });
    const at = moved ? "q" : "p";
    const t = tree(...Array.from({ length: n }, (_, i) => pane(`${at}${i}`, moved ? `s${i}` : undefined)));
    t.agents = t.panes.map((p) => ({ pane_id: p.pane_id, agent: "claude", agent_status: "idle" })) as never;
    const list = t.panes.map((_, i) => ({ pane: `p${i}`, session: moved ? `s${i}` : null }));
    t.panes = t.panes.map(counted); t.tabs = t.tabs.map(counted); t.agents = t.agents.map(counted);
    const index = indexTree(t);
    const next = follow(list, index);
    for (const b of next) paneName(index, b.pane);
    chatsOf(t, index);
    return { ids, all, next };
  };
  it.each([["in place", false], ["all moved to other panes", true]] as const)("grows with the tree, not with its square: %s", (_, moved) => {
    const [a, b] = [reads(500, moved), reads(1000, moved)];
    expect(b.next[999].pane).toBe(moved ? "q999" : "p999");
    expect(b.ids).toBe(2 * a.ids);
    expect(b.all).toBe(2 * a.all);
    expect(b.all).toBeLessThan(40 * 1000);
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
