import { describe, expect, it } from "vitest";
import type { Tree } from "./api";
import { changedPanes, foldNode, heldBy, laneFault, markOfNode, polled, wholeNode, type AgentRecord, type NodeEvent, type NodeStatus, type NodeView } from "./node";
import { joinTrees } from "./servers";

const status = (state: NodeStatus["state"], o: Partial<NodeStatus> = {}): NodeStatus => ({ state, error: null, as_of_ms: null, epoch: "e", missing: [], ...o });
const LIVE = status("live");
const record = (pane: string, o: Partial<AgentRecord> = {}): AgentRecord => ({
  pane_id: pane, away: false, session: `s-${pane}`, connected: true, status: "idle", model: null, mode: null, host: null, main: false, started_by: null, failed: false, asks: [], notes: [], dirs: null, ...o,
});
const tree = (...panes: string[]): Tree => ({
  workspaces: [{ workspace_id: "w1", number: 1, label: "atlas", focused: true, pane_count: panes.length, tab_count: panes.length, active_tab_id: null, agent_status: "idle", worktree: null }],
  tabs: panes.map((p, i) => ({ tab_id: `t-${p}`, workspace_id: "w1", number: i + 1, label: p, focused: false, pane_count: 1, agent_status: "idle" })),
  panes: panes.map((p) => ({ pane_id: p, workspace_id: "w1", tab_id: `t-${p}`, focused: false, agent: "deck-claude", agent_status: "idle" })),
  agents: panes.map((p) => ({ pane_id: p, workspace_id: "w1", tab_id: `t-${p}`, focused: false, agent: "deck-claude", agent_status: "idle" })),
}) as unknown as Tree;
const whole = (server = "a", n = 1) => wholeNode({ server, n, status: LIVE, tree: tree("p1", "p2"), agents: { p1: record("p1"), p2: record("p2") }, news: [] });
const event = (n: number, o: Partial<NodeEvent> = {}): NodeEvent => ({ server: "a", n, status: LIVE, ...o });
const fold = (v: NodeView | undefined, e: NodeEvent) => foldNode(v, e) as NodeView;

describe("the state of a node", () => {
  it("the same pane id on two nodes stays two chats", () => {
    const a = whole("a"), b = whole("b");
    expect([...a.agents.keys(), ...b.agents.keys()]).toEqual(["a|p1", "a|p2", "b|p1", "b|p2"]);
    expect(joinTrees([a.tree!, b.tree!]).panes.map((p) => p.pane_id)).toEqual(["a|p1", "a|p2", "b|p1", "b|p2"]);
    expect(a.tree!.agents[0].display_agent).toBe("Claude");
  });

  it("an event applies once and in order", () => {
    const v = whole();
    expect(foldNode(v, event(1 + 2))).toBe("gap");
    const next = fold(v, event(2, { agents: { p1: record("p1", { status: "working" }) } }));
    expect(next.agents.get("a|p1")!.status).toBe("working");
    expect(foldNode(next, event(2))).toBe("old");
    expect(foldNode(undefined, event(4))).toBe("gap");
  });

  it("the first event stands alone; where something is known it asks for the whole state", () => {
    const first = event(1, { tree: tree("p9"), agents: { p9: record("p9") } });
    const v = fold(undefined, first);
    expect([[...v.agents.keys()], v.tree!.panes.length]).toEqual([["a|p9"], 1]);
    // Of a new link, or late, after a state that has it: nothing tells which.
    expect([foldNode(whole("a", 7), first), foldNode(whole("a", 1), first)]).toEqual(["gap", "gap"]);
  });

  it("one changed record leaves every other the same object, and the tree", () => {
    const v = whole();
    const next = fold(v, event(2, { agents: { p1: record("p1", { status: "blocked" }) } }));
    expect(next.agents.get("a|p2")).toBe(v.agents.get("a|p2"));
    expect(next.tree).toBe(v.tree);
    expect(changedPanes(v, next)).toEqual(["a|p1"]);
    expect(changedPanes(next, fold(next, event(3)))).toEqual([]);
  });

  it("a chat that is gone is gone", () => {
    const v = whole();
    const next = fold(v, event(2, { agents: { p1: null }, tree: tree("p2") }));
    expect([...next.agents.keys()]).toEqual(["a|p2"]);
    expect(changedPanes(v, next)).toEqual(["a|p1"]);
    expect(changedPanes(v, undefined)).toEqual(["a|p1", "a|p2"]);
  });

  it("a patch changes its own items and keeps the others and their order", () => {
    const v = whole();
    const pane = { ...tree("p2").panes[0], agent_status: "working" } as Tree["panes"][number];
    const next = fold(v, event(2, { patch: { panes: [pane], roles: [{ pane_id: "p2", main: true }] } }));
    expect(next.tree!.panes.map((p) => [p.pane_id, p.agent_status])).toEqual([["a|p1", "idle"], ["a|p2", "working"]]);
    expect(next.tree!.panes[0]).toBe(v.tree!.panes[0]);
    expect(next.tree!.tabs).toBe(v.tree!.tabs);
    expect(next.tree!.roles).toEqual([{ pane_id: "a|p2", main: true }]);
  });

  it("opened and closed panes come without the rest, each in its place", () => {
    const at = (p: string, pos: number) => ({ ...tree(p).panes[0], tab_id: "t", pos }) as Tree["panes"][number];
    const base = { ...tree("p1", "p2"), tabs: [{ ...tree("p1").tabs[0], tab_id: "t" }], panes: [at("p1", 0), at("p2", 1)], roles: [{ pane_id: "p1", main: true }, { pane_id: "p2", main: false }] } as Tree;
    const v = wholeNode({ server: "a", n: 1, status: LIVE, tree: base, agents: {}, news: [] });
    const next = fold(v, event(2, { patch: { panes: [at("p3", 1), at("p2", 2)], agents: [tree("p3").agents[0]], roles: [{ pane_id: "p3", main: false }], placed: true } })).tree!;
    expect(next.panes.map((p) => p.pane_id)).toEqual(["a|p1", "a|p3", "a|p2"]);
    expect(next.agents.map((a) => a.pane_id)).toEqual(["a|p1", "a|p3", "a|p2"]);
    // A role that changed does not take the others with it.
    expect(next.roles!.map((r) => r.pane_id)).toEqual(["a|p1", "a|p2", "a|p3"]);
    const less = fold(v, event(2, { patch: { removed: { panes: ["p1"], agents: ["p1"], roles: ["p1"] } } })).tree!;
    expect([less.panes, less.agents, less.roles!].map((l) => l.map((x) => x.pane_id))).toEqual([["a|p2"], ["a|p2"], ["a|p2"]]);
    expect(less.panes[0]).toBe(v.tree!.panes[1]);
    expect(less.tabs).toBe(v.tree!.tabs);
  });

  it("news stay until others are told", () => {
    const news = [{ pane_id: "p1", session: "s", what: "ask" as const, id: "r", main: false, started_by: null }];
    const v = fold(whole(), event(2, { news }));
    expect(fold(v, event(3)).news).toBe(news);
    expect(fold(v, event(3, { news: [] })).news).toEqual([]);
  });
});

describe("how far it can be trusted", () => {
  it("marks", () => {
    const mark = (s: NodeStatus["state"], lane = false) => markOfNode(status(s), "deck-server", lane);
    expect([mark("live"), mark("live", true), mark("stale"), mark("offline"), mark("syncing", true), mark("older")]).toEqual([null, "lane", "old", "old", "syncing", "older"]);
    expect(markOfNode(status("none"), "herdr", true)).toBeNull();
    expect(markOfNode(undefined, "deck-server", true)).toBeNull();
  });
  it("why a question cannot be answered", () => {
    expect([heldBy(status("offline"), true), heldBy(status("stale"), false), heldBy(status("syncing"), false), heldBy(LIVE, true), heldBy(LIVE, false), heldBy(undefined, true)])
      .toEqual(["offline", "stale", "stale", "away", null, null]);
  });
  it("only stock and older servers are polled", () => {
    expect((["none", "older", "live", "stale", "syncing", "offline"] as const).map((s) => polled(status(s)))).toEqual([true, true, false, false, false, false]);
  });
  it("the second connection of a machine", () => {
    const lanes = [{ machine: "m", lane: "talk" as const, state: "down" as const }, { machine: "m", lane: "feed" as const, state: "through_talk" as const, error: "MaxSessions" }, { machine: "k", lane: "feed" as const, state: "up" as const }];
    expect([laneFault(lanes, "m"), laneFault(lanes, "k"), laneFault(lanes, "x"), laneFault(lanes, null)]).toEqual(["MaxSessions", null, null, null]);
  });
});
