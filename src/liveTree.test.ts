import { batch, createEffect, createRoot, createSignal } from "solid-js";
import { describe, expect, it, vi } from "vitest";
import type { AgentStatus, Tree } from "./api";
import { createDeckTree } from "./deckTree";
import { createLiveKeep } from "./liveTree";
import { foldNode, wholeNode, type AgentRecord, type NodeEvent, type NodeStatus, type NodeView } from "./node";
import { buildForest } from "./tree";
import { buildOrchestra } from "./orchestra";

vi.mock("./api", () => ({ api: {} }));
const { createNodeStore } = await import("./nodeStore");

const LIVE: NodeStatus = { state: "live", error: null, as_of_ms: null, epoch: "e", missing: [] };
const tabOf = (i: number, status: AgentStatus = "idle") => ({ tab_id: `t${i}`, workspace_id: `w${i % 50}`, number: i + 1, label: `run ${i}`, focused: false, pane_count: 1, agent_status: status, pos: i });
const paneOf = (i: number, status: AgentStatus = "idle") => ({ pane_id: `p${i}`, terminal_id: `p${i}`, workspace_id: `w${i % 50}`, tab_id: `t${i}`, focused: false, agent: "deck-claude", agent_status: status, title: "x", pos: 0 });
/** `n` chats in 50 spaces; the first is MAIN and started every tenth of the others. */
const treeOf = (n: number): Tree => ({
  workspaces: Array.from({ length: 50 }, (_, i) => ({ workspace_id: `w${i}`, number: i + 1, label: `space ${i}`, focused: i === 0, pane_count: 1, tab_count: 1, active_tab_id: "", agent_status: "idle" as const })),
  tabs: Array.from({ length: n }, (_, i) => tabOf(i)),
  panes: Array.from({ length: n }, (_, i) => paneOf(i)),
  agents: Array.from({ length: n }, (_, i) => paneOf(i)),
  roles: Array.from({ length: n }, (_, i) => ({ pane_id: `p${i}`, main: i === 0, started_by: i && i % 10 === 0 ? "p0" : null, failed: false })),
}) as unknown as Tree;
const event = (n: number, o: Partial<NodeEvent> = {}): NodeEvent => ({ server: "a", n, status: LIVE, ...o });
const statusPatch = (i: number, status: AgentStatus) => ({ patch: { panes: [paneOf(i, status)], agents: [paneOf(i, status)], tabs: [tabOf(i, status)] } }) as Partial<NodeEvent>;

describe("a tree that changes in place", () => {
  const start = (n = 20) => {
    const keep = createLiveKeep();
    return { keep, v: wholeNode({ server: "a", n: 1, status: LIVE, tree: treeOf(n), agents: {}, news: [] }, keep) };
  };
  const fold = (v: NodeView, e: NodeEvent, keep: ReturnType<typeof createLiveKeep>) => foldNode(v, e, keep) as NodeView;

  it("a status changes in its item; the tree stands, and so do the forest and its rows", () => {
    const { keep, v } = start();
    const forest = buildForest(v.tree!), model = buildOrchestra(v.tree!, "a");
    const next = fold(v, event(2, statusPatch(10, "working")), keep);
    expect(next.tree).toBe(v.tree);
    expect(v.tree!.panes[10].agent_status).toBe("working");
    expect(model.mains[0].counts.run).toBe(1);
    expect(forest.mains[0].workers[0]).toMatchObject({ id: "a|p10", status: "working" });
  });

  it("a name or a place makes a new tree of the same other items", () => {
    const { keep, v } = start();
    const next = fold(v, event(2, { patch: { tabs: [{ ...tabOf(3, "blocked"), label: "renamed" }] } as never }), keep);
    expect(next.tree).not.toBe(v.tree);
    expect([next.tree!.tabs[3].label, next.tree!.tabs[3].agent_status, v.tree!.tabs[3].label]).toEqual(["renamed", "blocked", "run 3"]);
    expect(next.tree!.tabs[4]).toBe(v.tree!.tabs[4]);
    expect(next.tree!.panes).toBe(v.tree!.panes);
  });

  it("the whole tree again (a new link) is the same one when nothing moved", () => {
    const { keep, v } = start();
    const again = treeOf(20);
    again.agents[5].agent_status = "blocked";
    const next = wholeNode({ server: "a", n: 1, status: LIVE, tree: again, agents: {}, news: [] }, keep);
    expect(next.tree).toBe(v.tree);
    expect(v.tree!.agents[5].agent_status).toBe("blocked");
    const less = wholeNode({ server: "a", n: 1, status: LIVE, tree: treeOf(19), agents: {}, news: [] }, keep);
    expect(less.tree!.panes).toHaveLength(19);
    expect(less.tree!.panes[0]).toBe(v.tree!.panes[0]);
  });

  it("what left and came again is a new item", () => {
    const { keep, v } = start();
    const gone = fold(v, event(2, { patch: { removed: { panes: ["p4"], agents: ["p4"] } } }), keep);
    expect(gone.tree!.panes).toHaveLength(19);
    const back = fold(gone, event(3, { patch: { panes: [paneOf(4, "working")], placed: true } as never }), keep);
    expect(back.tree!.panes.map((p) => p.pane_id)).toEqual(v.tree!.panes.map((p) => p.pane_id));
    expect(back.tree!.panes.find((p) => p.pane_id === "a|p4")!.agent_status).toBe("working");
  });

  it("copies like any object", () => {
    const { v } = start();
    expect(structuredClone(v.tree!.panes[0])).toMatchObject({ pane_id: "a|p0", agent_status: "idle", title: "x" });
  });
});

describe("the work one change makes among 5000 chats", () => {
  const N = 5000;
  const record = (i: number, status: AgentRecord["status"] = "idle"): AgentRecord => ({
    pane_id: `p${i}`, away: false, session: `s${i}`, connected: true, status, model: null, mode: null, host: null, main: i === 0, started_by: null, failed: false, asks: [], notes: [], dirs: null,
  });
  it("one status: nothing is built again, and one row is drawn", async () => {
    let node: (e: NodeEvent) => void = () => {};
    const put: (() => void)[] = [];
    const nothing = async () => null;
    const store = createNodeStore({
      state: async () => [{ server: "a", n: 1, status: LIVE, tree: treeOf(N), agents: Object.fromEntries(Array.from({ length: N }, (_, i) => [`p${i}`, record(i)])), news: [] }],
      ack: nothing, told: nothing, dir: async (_s, hash) => ({ hash, kind: "models", items: [] }), ask: nothing, chatOpen: async () => 1, chatClose: nothing, chatAck: nothing,
      onNode: async (cb) => { node = cb; }, onChat: nothing,
    }, (work) => put.push(work));
    await store.start();
    const work = { tree: 0, index: 0, forest: 0, owners: 0, rows: 0, chats: 0 };
    const touched: string[][] = [];
    store.onRecords((panes) => touched.push(panes));
    const [servers] = createSignal(["a"]);
    const stop = createRoot((dispose) => {
      const deck = createDeckTree({ servers, treeOf: (id) => store.treeOf(id) ?? undefined, scope: () => null });
      createEffect(() => { deck.fullTree(); work.tree++; });
      createEffect(() => { deck.fullIndex(); deck.treeIndex(); work.index++; });
      createEffect(() => { deck.forest(); work.forest++; });
      createEffect(() => { deck.owners(); work.owners++; });
      for (let i = 0; i < N; i++) {
        const id = `a|p${i}`;
        createEffect(() => { deck.fullIndex().agents.get(id)?.agent_status; work.rows++; });
        createEffect(() => { store.agentOf(id); work.chats++; });
      }
      return dispose;
    });
    expect(work).toEqual({ tree: 1, index: 1, forest: 1, owners: 1, rows: N, chats: N });
    const run = async (e: NodeEvent) => {
      for (const k of Object.keys(work) as (keyof typeof work)[]) work[k] = 0;
      touched.length = 0;
      node(e);
      batch(() => { for (const w of put.splice(0)) w(); });
      await Promise.resolve();
    };

    await run(event(2, { ...statusPatch(70, "working"), agents: { p70: record(70, "working") } }));
    expect(work).toEqual({ tree: 0, index: 0, forest: 0, owners: 0, rows: 1, chats: 1 });
    expect(touched).toEqual([["a|p70"]]);

    await run(event(3, { agents: { p71: record(71, "blocked") } }));
    expect(work).toEqual({ tree: 0, index: 0, forest: 0, owners: 0, rows: 0, chats: 1 });

    // A name is of the structure: once each, and no more.
    await run(event(4, { patch: { tabs: [{ ...tabOf(9), label: "renamed" }] } as never }));
    expect([work.tree, work.index, work.forest, work.owners, work.chats]).toEqual([1, 1, 1, 1, 0]);
    stop();
  });

  it("a patch makes only the items that are new", () => {
    const keep = createLiveKeep();
    let v = wholeNode({ server: "a", n: 1, status: LIVE, tree: treeOf(N), agents: {}, news: [] }, keep);
    const made = keep.made();
    for (let i = 0; i < 100; i++) v = foldNode(v, event(i + 2, statusPatch(i, "working")), keep) as NodeView;
    expect(keep.made()).toBe(made);
    foldNode(v, event(102, { patch: { tabs: [{ ...tabOf(1), label: "other" }] } as never }), keep);
    expect(keep.made()).toBe(made + 1);
  });
});
