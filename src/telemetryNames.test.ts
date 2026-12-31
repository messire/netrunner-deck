/** Names in TELEMETRY (#218): one rule for every row, from the replies of the row's own node, and no figure touched by them. Made-up names only. */
import { describe, expect, it } from "vitest";
import sample from "./fixtures/usage-rpc.json";
import { METRICS, SLICES, botOf, buildView, lineLabels, rowLabels, rowLine, shortId, type NodeReply, type Slice } from "./telemetry";
import type { UsageGroup, UsageReport, UsageRow } from "./usage-rpc";

const base = sample["deck.usage.report"] as unknown as UsageReport;
const [ATLAS, OTHER] = ["bot-0000000a1b2c3", "bot-0000000d4e5f6"];
const cell = base.groups.consumers.rows[0].cell;
const EDGES = [base.coverage.from!, base.now];
const group = (id: string, name: string | null): UsageGroup => ({ key: `construct/${id}`, name, cell });
/** A node with these consumers. */
const node = (id: string, rows: UsageGroup[], store = `store-${id}`): NodeReply =>
  ({ id, name: `node-${id}`, report: { ...base, store_id: store, buckets: [base.total], groups: { ...base.groups, consumers: { rows, other: null } } } });
const texts = (all: NodeReply[], slice: Slice = "consumers") => { const v = buildView(EDGES, all, slice, "tokens"), by = rowLabels(v.rows, slice, all); return Object.fromEntries(v.rows.map((r) => [r.key, by.get(r.id)!.text])); };
const task = (key: string, title: string | null): UsageRow => ({ key, title, project: null, first: 0, last: 0, cell });
const line = (n: string, key: string, title: string | null, level: "task" | "session" | "agent" | "stage" = "task", store = `store-${n}`) => rowLine("p", n, level, base.header, task(key, title), "tokens", store);
const lineTexts = (lines: ReturnType<typeof line>[], all: NodeReply[]) => { const by = lineLabels(lines, all); return lines.map((l) => by.get(l.id)!.text); };

describe("groups", () => {
  it("a bot by its name, with its whole id beside it; the roles stay words", () => {
    const all = [node("a", [group(ATLAS, "Atlas"), { key: "main", name: null, cell }, { key: "worker", name: null, cell }, { key: "component/slack", name: null, cell }, { key: "unknown", name: null, cell }])];
    expect(texts(all)).toEqual({ [`construct/${ATLAS}`]: "CONSTRUCT · Atlas", main: "MAIN", worker: "WORKER", "component/slack": "SERVICE · slack", unknown: "UNKNOWN" });
    const by = rowLabels(buildView(EDGES, all, "consumers", "tokens").rows, "consumers", all);
    expect([by.get(`key:construct/${ATLAS}`)!.id, by.get("key:main")!.id, by.get("key:unknown")!.id]).toEqual([ATLAS, null, null]);
    expect([botOf("consumers", `construct/${ATLAS}`), botOf("consumers", "worker"), botOf("models", "construct/x")]).toEqual([ATLAS, null, null]);
  });
  it("no name (an older server, a bot that is gone): the kind and a short id", () => {
    expect(texts([node("a", [group(ATLAS, null)])])).toEqual({ [`construct/${ATLAS}`]: "CONSTRUCT · a1b2c3" });
    expect([shortId("11111111-1111-4111-8111-111111111111"), shortId("news")]).toEqual(["11111111", "news"]);
    const all = [node("a", [])];
    all[0].report!.groups.identities = { rows: [{ key: "11111111-0000-4000-8000-000000000001", name: null, cell }], other: null };
    expect(Object.values(texts(all, "identities"))).toEqual(["IDENTITY · 11111111"]);
  });
  it("same names are told apart by the node, on one node by a short id", () => {
    expect(Object.values(texts([node("a", [group(ATLAS, "Atlas")]), node("b", [group(OTHER, "Atlas")])])).sort()).toEqual(["CONSTRUCT · Atlas · node-a", "CONSTRUCT · Atlas · node-b"]);
    expect(Object.values(texts([node("a", [group(ATLAS, "Atlas"), group(OTHER, "Atlas")])])).sort()).toEqual(["CONSTRUCT · Atlas · a1b2c3", "CONSTRUCT · Atlas · d4e5f6"]);
  });
  it("one bot under two names shows both, and stays one row", () => {
    expect(texts([node("a", [group(ATLAS, "Atlas")]), node("b", [group(ATLAS, "Beacon")])])).toEqual({ [`construct/${ATLAS}`]: "CONSTRUCT · Atlas (node-a) / Beacon (node-b)" });
  });
  it("two nodes of one name are told apart", () => {
    const all = [node("a", []), { ...node("b", []), name: "node-a" }];
    expect(Object.values(texts(all, "nodes")).sort()).toEqual(["node-a · a", "node-a · b"]);
  });
  it("a second server over the same store may know the name the first does not; another store's name is not taken", () => {
    const key = `construct/${ATLAS}`;
    expect(texts([node("a", [group(ATLAS, null)], "one"), node("b", [group(ATLAS, "Atlas")], "one")])[key]).toBe("CONSTRUCT · Atlas");
    const apart = [node("a", [group(ATLAS, null)]), node("b", [group(ATLAS, "Atlas")])];
    expect(lineTexts([line("a", `bot/${ATLAS}`, null), line("b", `bot/${ATLAS}`, null)], apart)).toEqual(["CONSTRUCT · a1b2c3 · ROUNDS", "Atlas · ROUNDS"]);
  });
  it("a rename changes no figure, no id and no order", () => {
    const at = (name: string | null) => [node("a", [group(ATLAS, name), group(OTHER, "Beacon")])];
    const bare = (all: NodeReply[], s: Slice, m: (typeof METRICS)[number]) => buildView(EDGES, all, s, m).rows.map(({ name: _, names: __, ...r }) => r);
    for (const s of SLICES) for (const m of METRICS) expect(bare(at("Atlas two"), s, m)).toEqual(bare(at("Atlas"), s, m));
  });
});

describe("lines of the detail", () => {
  const all = [node("a", [group(ATLAS, "Atlas")]), node("b", [group(ATLAS, "Beacon")])];
  it("a bot's task: the bot of that node and the title, else its own key, which may hold a slash", () => {
    expect(lineTexts([line("a", `bot/${ATLAS}/q/1`, "Answer in acme"), line("a", `bot/${ATLAS}/q/2`, null), line("a", `bot/${ATLAS}`, null), line("b", `bot/${ATLAS}/q/2`, null)], all))
      .toEqual(["Atlas · Answer in acme", "Atlas · q/2", "Atlas · ROUNDS", "Beacon · q/2"]);
  });
  it("the same local id and title on two nodes: by the node; two tasks of one title on one node: by a short id", () => {
    expect(lineTexts([line("a", "t-1", "Weekly"), line("b", "t-1", "Weekly")], all)).toEqual(["Weekly · node-a", "Weekly · node-b"]);
    expect(lineTexts([line("a", "t-1", "Weekly"), line("a", "t-2", "Weekly")], all)).toEqual(["Weekly · t-1", "Weekly · t-2"]);
    expect(lineTexts([line("a", `bot/${ATLAS}/question/1767000000.000100`, "Answer"), line("a", `bot/${ATLAS}/question/1767000000.000200`, "Answer")], all)).toEqual(["Atlas · Answer · 000100", "Atlas · Answer · 000200"]);
  });
  it("without a title: the kind and a short id; helpers and stages by their own word; unknown stays unknown", () => {
    const id = "22222222-2222-4222-8222-222222222222";
    expect(lineTexts([line("a", id, null), line("a", "unknown", null)], all)).toEqual(["TASK · 22222222", "UNKNOWN"]);
    expect(lineTexts([line("a", id, null, "session")], all)).toEqual(["RUN · 22222222"]);
    expect(lineTexts([line("a", "main", null, "agent"), line("a", "code-reviewer", null, "agent")], all)).toEqual(["THE CONVERSATION ITSELF", "code-reviewer"]);
    expect(lineTexts([line("a", "review", null, "stage")], all)).toEqual(["REVIEW"]);
  });
  it("a late line of a store its node no longer has gets no name of the new one", () => {
    const old = line("a", `bot/${ATLAS}/q`, null, "task", "store-before");
    expect(lineTexts([old], all)).toEqual(["CONSTRUCT · a1b2c3 · q"]);
    // The reply is gone or never came: nobody else's name.
    expect(lineTexts([line("a", `bot/${ATLAS}/q`, null)], [{ id: "a", name: "node-a", error: "not allowed" }, all[1]])).toEqual(["CONSTRUCT · a1b2c3 · q"]);
  });
});
