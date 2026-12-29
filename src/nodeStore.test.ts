import { describe, expect, it, vi } from "vitest";

vi.mock("./api", () => ({ api: {} }));
const { createNodeStore } = await import("./nodeStore");
import type { AgentRecord, AskRecord, ChatEvent, NodeEvent, NodeStatus, NodeWhole } from "./node";

const status = (state: NodeStatus["state"]): NodeStatus => ({ state, error: null, as_of_ms: null, epoch: "e", missing: [] });
const LIVE = status("live");
const record = (pane: string, o: Partial<AgentRecord> = {}): AgentRecord => ({
  pane_id: pane, away: false, session: `s-${pane}`, connected: true, status: "idle", model: null, mode: null, host: null, main: false, started_by: null, failed: false, asks: [], notes: [], dirs: null, ...o,
});
const whole = (server: string, n: number, agents: AgentRecord[] = [record("p1")], o: Partial<NodeWhole> = {}): NodeWhole =>
  ({ server, n, status: LIVE, tree: null, agents: Object.fromEntries(agents.map((r) => [r.pane_id, r])), news: [], ...o });
const event = (n: number, o: Partial<NodeEvent> = {}, server = "a"): NodeEvent => ({ server, n, status: LIVE, ...o });
const settle = async () => { for (let i = 0; i < 10; i++) await Promise.resolve(); };

/** The store over a Rust side played by the test; what was put off runs with `run`. */
function deck(state: NodeWhole[]) {
  const put: (() => void)[] = [];
  let node: (e: NodeEvent) => void = () => {}, chat: (e: ChatEvent) => void = () => {};
  const opens: { pane: string; ok: (gen: number) => void; fail: (e: unknown) => void }[] = [];
  const io = {
    state: vi.fn(async () => state),
    ack: vi.fn(async (_s: string, _n: number) => null), told: vi.fn(async () => null),
    dir: vi.fn(async (_s: string, hash: string) => ({ hash, kind: "models" as const, items: [{ value: hash }] })),
    ask: vi.fn(async (_p: string, _r: string): Promise<unknown> => null),
    chatOpen: vi.fn((pane: string) => new Promise<number>((ok, fail) => { opens.push({ pane, ok, fail }); })),
    chatClose: vi.fn(async (_g: number) => null), chatAck: vi.fn(async (_g: number, _n: number) => null),
    onNode: async (cb: typeof node) => { node = cb; }, onChat: async (cb: typeof chat) => { chat = cb; },
  };
  const store = createNodeStore(io, (work) => put.push(work));
  const run = async () => { await settle(); for (const w of put.splice(0)) w(); await settle(); };
  return { store, io, opens, run, says: (v: NodeWhole[]) => { state = v; }, node: (e: NodeEvent) => node(e), chat: (e: ChatEvent) => chat(e) };
}
const said = (seq: number, text: string, uuid = `u${seq}`) => ({ seq, msg: { type: "assistant", uuid, message: { id: `m${seq}`, content: [{ type: "text", text }] } } });
const snapshot = (events: unknown[], o: object = {}) => ({ event: "deck.chat.snapshot", data: { epoch: "e", seq: 0, resumed: false, meter: {}, events, ...o } });
const chatLines = (gen: number, n: number, lines: unknown[], pane = "p1", server = "a"): ChatEvent => ({ gen, n, server, pane_id: pane, older: false, lines });
const texts = (d: ReturnType<typeof deck>, pane = "a|p1") => d.store.agentOf(pane)?.said.map((s) => s.text);

describe("nodes", () => {
  it("shows all there is at once, then what changes, and confirms every event", async () => {
    const d = deck([whole("a", 1)]);
    expect(d.store.known()).toBeNull();
    await d.store.start();
    expect([d.store.known(), d.store.agentOf("a|p1")?.sessionId]).toEqual([true, "s-p1"]);
    d.node(event(2, { agents: { p1: record("p1", { status: "working" }) } }));
    d.node(event(3, { agents: { p2: record("p2") } }));
    expect(d.store.agentOf("a|p1")?.busy).toBe(false);
    await d.run();
    expect([d.store.agentOf("a|p1")?.busy, !!d.store.agentOf("a|p2")]).toEqual([true, true]);
    expect(d.io.ack.mock.calls).toEqual([["a", 2], ["a", 3]]);
  });

  it("reads all of it again after a gap, and still confirms", async () => {
    const d = deck([whole("a", 1)]);
    await d.store.start();
    d.says([whole("a", 6, [record("p1", { status: "blocked" })])]);
    d.node(event(5));
    await d.run();
    expect(d.io.state).toHaveBeenCalledTimes(2);
    expect(d.io.ack.mock.calls).toEqual([["a", 5]]);
    expect(d.store.agentOf("a|p1")?.busy).toBe(true);
    d.node(event(7, { agents: { p1: record("p1") } }));
    await d.run();
    expect(d.store.agentOf("a|p1")?.busy).toBe(false);
  });

  it("an event from before the whole state changes nothing", async () => {
    const d = deck([whole("a", 5, [record("p1", { status: "working" })])]);
    const started = d.store.start();
    await Promise.resolve();
    d.node(event(4, { agents: { p1: record("p1") } }));
    await started; await d.run();
    expect(d.store.agentOf("a|p1")?.busy).toBe(true);
    expect(d.io.ack).toHaveBeenCalledWith("a", 4);
  });

  it("a chat keeps its state object while others change", async () => {
    const d = deck([whole("a", 1, [record("p1"), record("p2")])]);
    await d.store.start();
    const was = d.store.agentOf("a|p2");
    d.node(event(2, { agents: { p1: record("p1", { status: "working" }) } }));
    await d.run();
    expect(d.store.agentOf("a|p2")).toBe(was);
  });

  it("a server that left takes its chats along; a chat that vanished goes alone", async () => {
    const d = deck([whole("a", 1, [record("p1"), record("p2")]), whole("b", 1)]);
    await d.store.start();
    d.node(event(2, { agents: { p1: null } }));
    await d.run();
    expect([d.store.agentOf("a|p1"), !!d.store.agentOf("a|p2")]).toEqual([undefined, true]);
    d.store.keep(["b"]);
    expect([d.store.agentOf("a|p2"), d.store.statusOf("a"), !!d.store.agentOf("b|p1")]).toEqual([undefined, undefined, true]);
  });

  it("tells of opened chats, those handed over with the whole state too", async () => {
    const d = deck([whole("a", 1, [record("p1")], { opened: ["p1"] })]);
    const got: string[][] = [];
    d.store.onOpened((p) => got.push(p));
    await d.store.start();
    d.node(event(2, { agents: { p2: record("p2") }, opened: ["p2"] }));
    await d.run();
    expect(got).toEqual([["a|p1"], ["a|p2"]]);
    // The state read after a gap repeats what was not confirmed.
    d.says([whole("a", 9, [record("p1"), record("p2")], { opened: ["p2"] })]);
    d.node(event(8));
    await d.run();
    expect(got).toHaveLength(2);
  });

  it("a Rust side without nodes: everything is polled", async () => {
    const d = deck([]);
    d.io.state.mockRejectedValue("Command node_state not found");
    await d.store.start();
    await settle();
    expect(d.store.known()).toBe(false);
  });

  it("completes every question without its input once the server is live, on screen or not", async () => {
    const ask: AskRecord = { request_id: "r1", tool: "Bash", more: true, answerable: false };
    const d = deck([whole("a", 1, [record("p1"), record("p2", { asks: [ask] })], { status: status("stale") })]);
    await d.store.start();
    expect(d.io.ask).not.toHaveBeenCalled();
    expect(d.store.agentOf("a|p2")?.asks[0]).toMatchObject({ more: true, answerable: false });
    d.io.ask.mockRejectedValueOnce("busy");
    d.node(event(2));
    await d.run();
    expect(d.io.ask.mock.calls).toEqual([["a|p2", "r1"]]);
    await d.run(); // refused: asked again later
    expect(d.io.ask).toHaveBeenCalledTimes(2);
    d.node(event(3, { agents: { p2: record("p2", { asks: [{ ...ask, more: undefined, input: { command: "ls" }, answerable: true }] }) } }));
    await d.run();
    expect(d.store.agentOf("a|p2")?.asks[0]).toMatchObject({ more: false, answerable: true, input: { command: "ls" } });
    expect(d.io.ask).toHaveBeenCalledTimes(2);
  });

  it("a late first event is not taken for the state: all of it is read again", async () => {
    const d = deck([whole("a", 1, [record("p1", { status: "working" })])]);
    await d.store.start();
    d.says([whole("a", 3, [record("p1", { status: "blocked" })])]);
    d.node(event(1, { agents: { p1: record("p1") } }));
    await d.run();
    expect(d.io.state).toHaveBeenCalledTimes(2);
    expect(d.store.agentOf("a|p1")?.busy).toBe(true);
    // Before the first state is there it may be of another link than that.
    const e = deck([whole("a", 4)]);
    const started = e.store.start();
    await Promise.resolve();
    e.node(event(1));
    await started; await e.run();
    expect(e.io.state).toHaveBeenCalledTimes(2);
  });

  it("a pane that left and came again is opened anew", async () => {
    const panes = (...ids: string[]) => ({ workspaces: [], tabs: [], agents: [], panes: ids.map((pane_id) => ({ pane_id, tab_id: "t", workspace_id: "w" })) }) as unknown as NodeWhole["tree"];
    const d = deck([whole("a", 1, [], { tree: panes("p1") })]);
    const got: string[][] = [];
    d.store.onOpened((p) => got.push(p));
    await d.store.start();
    for (const e of [event(2, { opened: ["p2"], tree: panes("p1", "p2") }), event(3, { tree: panes("p1") }), event(4, { opened: ["p2"], tree: panes("p1", "p2") })]) { d.node(e); await d.run(); }
    expect(got).toEqual([["a|p2"], ["a|p2"]]);
  });

  it("errors of the account before stay away, the same words of the next turn do not", async () => {
    const failed = (id: string) => record("p1", { failed: true, failed_turn: { id }, notes: [{ kind: "error", text: "limit" }] });
    const d = deck([whole("a", 1, [failed("t1")])]);
    await d.store.start();
    const notes = () => d.store.agentOf("a|p1")?.notes.map((x) => x.text);
    d.store.clearServerErrors("a");
    expect(notes()).toEqual([]);
    d.node(event(2, { agents: { p1: { ...failed("t1"), model: "x" } } })); await d.run();
    expect(notes()).toEqual([]);
    d.node(event(3, { agents: { p1: failed("t2") } })); await d.run();
    expect(notes()).toEqual(["limit"]);
    // Also from a server that does not name the turn: the errors were gone in between.
    d.store.clearServerErrors("a");
    d.node(event(4, { agents: { p1: record("p1") } })); await d.run();
    d.node(event(5, { agents: { p1: failed("t2") } })); await d.run();
    expect(notes()).toEqual(["limit"]);
  });

  it("reads a list once by its hash", async () => {
    const dirs = { commands: null, models: "h1" };
    const d = deck([whole("a", 1, [record("p1", { dirs }), record("p2", { dirs })])]);
    await d.store.start();
    d.store.modelNames(); await settle();
    expect(d.store.modelNames()).toEqual(["h1"]);
    expect(d.io.dir).toHaveBeenCalledTimes(1);
  });
});

describe("the chat on screen", () => {
  const open = async () => { const d = deck([whole("a", 1, [record("p1"), record("p2")])]); await d.store.start(); return d; };

  it("keeps what comes before its number is known, and nothing of another", async () => {
    const d = await open();
    d.store.showChat("a|p1");
    d.chat(chatLines(1, 1, [snapshot([said(1, "one")])]));
    d.chat(chatLines(9, 1, [snapshot([said(1, "of another stream")])]));
    expect(texts(d)).toEqual([]);
    d.opens[0].ok(1); await settle();
    expect(texts(d)).toEqual(["one"]);
    d.chat(chatLines(1, 2, [{ event: "deck.chat.event", data: said(2, "two") }]));
    expect(texts(d)).toEqual(["one", "two"]);
    await d.run();
    expect(d.io.chatAck.mock.calls).toEqual([[1, 1], [9, 1], [1, 2]]);
  });

  it("late events of the chat before are dropped", async () => {
    const d = await open();
    d.store.showChat("a|p1"); d.opens[0].ok(1); await settle();
    d.store.showChat("a|p2");
    d.chat(chatLines(1, 1, [snapshot([said(1, "late")])]));
    d.opens[1].ok(2); await settle();
    d.chat(chatLines(1, 2, [{ event: "deck.chat.event", data: said(2, "later") }]));
    expect([texts(d, "a|p2"), texts(d)]).toEqual([[], []]);
    d.chat(chatLines(2, 1, [snapshot([said(1, "its own")], {})], "p2"));
    expect(texts(d, "a|p2")).toEqual(["its own"]);
  });

  it("one is opened at a time, and the last one asked for is the last one opened", async () => {
    const d = await open();
    d.store.showChat("a|p1"); d.store.showChat("a|p2"); d.store.showChat("b|p9"); d.store.showChat("a|p2");
    expect(d.opens.map((o) => o.pane)).toEqual(["a|p1"]);
    d.opens[0].ok(1); await settle();
    expect(d.opens.map((o) => o.pane)).toEqual(["a|p1", "a|p2"]);
    d.opens[1].ok(2); await settle();
    d.chat(chatLines(2, 1, [snapshot([said(1, "here")])], "p2"));
    expect(texts(d, "a|p2")).toEqual(["here"]);
    d.store.showChat(null);
    expect(d.io.chatClose.mock.calls).toEqual([[2]]);
  });

  it("left and shown again while it is being opened: that one is taken, with what came first", async () => {
    const d = await open();
    d.store.showChat("a|p1"); d.store.showChat("a|p2");
    d.chat(chatLines(1, 1, [snapshot([said(1, "one")])]));
    d.store.showChat("a|p1");
    d.opens[0].ok(1); await settle();
    expect(d.opens).toHaveLength(1);
    expect(texts(d)).toEqual(["one"]);
  });

  it("is opened again when its server was linked anew, however short it was away", async () => {
    const d = await open();
    d.store.showChat("a|p1"); d.opens[0].ok(1); await settle();
    // The state read after the first event of the new link.
    d.says([whole("a", 1, [record("p1"), record("p2")])]);
    d.node(event(1, { agents: { p1: record("p1") } }));
    await d.run();
    expect(d.opens.map((o) => o.pane)).toEqual(["a|p1", "a|p1"]);
    d.opens[1].ok(2); await settle();
    d.chat(chatLines(2, 1, [snapshot([said(1, "after")])]));
    expect(texts(d)).toEqual(["after"]);
    // Out of the list of servers and in it again.
    d.store.keep([]); d.store.keep(["a"]); await d.run();
    expect(d.opens).toHaveLength(3);
  });

  it("one that was being opened when its server was linked anew is opened once more", async () => {
    const d = await open();
    d.store.showChat("a|p1");
    d.says([whole("a", 1, [record("p1"), record("p2")])]);
    d.node(event(1, { agents: { p1: record("p1") } }));
    await d.run();
    expect(d.opens).toHaveLength(1);
    // The stream of the old link: nothing comes of it any more.
    d.opens[0].ok(1); await settle();
    expect(d.opens).toHaveLength(2);
    d.opens[1].ok(2); await settle();
    d.chat(chatLines(1, 1, [snapshot([said(1, "late")])]));
    d.chat(chatLines(2, 1, [snapshot([said(1, "now")])]));
    expect(texts(d)).toEqual(["now"]);
  });

  it("what an older server's chat showed last stays until its list is newer", async () => {
    const older = { status: status("older") };
    const d = deck([whole("a", 1, [record("p1", { status: "working" }), record("p2")], older)]);
    await d.store.start();
    d.store.showChat("a|p1"); d.opens[0].ok(1); await settle();
    const line = (seq: number, msg: object) => ({ event: "deck.agent.event", data: { epoch: "x", seq, msg } });
    d.chat({ ...chatLines(1, 1, [line(1, { type: "system", subtype: "init", session_id: "s-p1" }), line(2, { type: "result", subtype: "success", session_id: "s-p1" })]), older: true });
    expect(d.store.agentOf("a|p1")?.busy).toBe(false);
    d.store.showChat("a|p2");
    expect(d.store.agentOf("a|p1")?.busy).toBe(false);
    d.node(event(2, { ...older, agents: { p1: record("p1", { status: "blocked" }) } }));
    await d.run();
    expect(d.store.agentOf("a|p1")?.busy).toBe(true);
  });

  it("five restarts of the server double nothing", async () => {
    const d = await open();
    d.store.showChat("a|p1"); d.opens[0].ok(1); await settle();
    for (let i = 1; i <= 5; i++) d.chat(chatLines(1, i, [snapshot([said(1, "one"), said(2, "two")], { epoch: `e${i}`, seq: 2 })]));
    d.chat(chatLines(1, 6, [snapshot([said(2, "two"), said(3, "three")], { epoch: "e5", seq: 3, resumed: true })]));
    expect(texts(d)).toEqual(["one", "two", "three"]);
  });

  it("closes the stream a page before this one left open", async () => {
    const d = await open();
    d.chat(chatLines(7, 3, []));
    expect(d.io.chatClose.mock.calls).toEqual([[7]]);
  });

  it("a stream that cannot be opened says why and is tried again", async () => {
    const d = await open();
    d.store.showChat("a|p1"); d.opens[0].fail("no route"); await settle();
    expect(d.store.agentOf("a|p1")?.linkError).toBe("no route");
    await d.run();
    expect(d.opens).toHaveLength(2);
    d.opens[1].ok(2); await settle();
    d.chat(chatLines(2, 1, [snapshot([])]));
    expect(d.store.agentOf("a|p1")?.linkError).toBeNull();
  });
});
