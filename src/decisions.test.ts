import { describe, expect, it } from "vitest";
import type { Construct, ConstructNode, Hold } from "./constructs";
import { askOf, blockOf, decisionsOf, laterAt, news, noteOf, settle, sorted, waiting, waitingFor, SETTLED_MS, type Decision } from "./decisions";

const HOUR = 3_600_000, NOW = 100 * HOUR;
const bot = (o: Partial<Construct> = {}): Construct => ({
  id: "bot-1", name: "Atlas", about: "", owner: "me", version: 1, last_version: 1, revision: 1, trigger: { kind: "live" }, desired: "active", state: "active", reason: null, waiting: null, running: null, listening: null, next_ms: null,
  last_ok_ms: null, failures: 0, last_run: null, pending: 0, attention: 0, asks: [], ai_today: 0, ai_total: 0, ai_per_day: 50, trial: "ok", tested: true, leaving: null, arriving: false, ...o,
});
const hold = (id: string, o: Partial<Hold> = {}): Hold => ({
  id, bot: "bot-1", bot_version: 1, revision: 1, task: null, run: "1.1", who: null, kind: "call", tool: "Bash", call: { command: "npm publish" }, cwd: "/srv/app", digest: "d", rule: "publish", risk: "publishes", advice: null, consequence: null, thread: null,
  due: null, at_ms: NOW - HOUR, state: "open", seq: 1, before: null, text: null, until_ms: null, ...o,
});
const node = (holds: Hold[], o: Partial<ConstructNode> = {}): ConstructNode => ({ id: "a", name: "Local", at: NOW, error: null, old: false, bots: [bot({ attention: holds.length })], broken: [], skew: 0, features: ["holds"], holds, archived: 0, migration: null, ice: true, ...o });
const ids = (l: Decision[]) => l.map((d) => d.hold?.id ?? d.kind);

describe("what waits for the user", () => {
  it("is one list of holds, rights, unknown writes and chats, each as what it is", () => {
    const chat = bot({ id: "chat:p", name: "PR chat", chat: { pane: "a|p", asks: true, linked: true, ends_ms: 0 } });
    const all = decisionsOf([node([hold("H-1")], { bots: [bot({ attention: 3, asks: [{ version: 2, wants: ["network", "read /srv"] }] }), chat] })]);
    expect(all.map((d) => [d.kind, d.n, d.hold?.id ?? null, d.pane]).sort()).toEqual([["call", 1, "H-1", null], ["chat", 1, null, "a|p"], ["rights", 1, null, null], ["writes", 2, null, null]]);
    expect(all.find((d) => d.kind === "rights")!.ask).toBe("network, read /srv");
    expect(waiting(all)).toBe(5);
  });
  it("overdue and nearly due come first, then what holds up work by its age, then rights", () => {
    const all = decisionsOf([node([hold("new", { at_ms: NOW - HOUR }), hold("old", { at_ms: NOW - 9 * HOUR }), hold("soon", { due: NOW + HOUR }), hold("over", { due: NOW - HOUR }), hold("far", { due: NOW + 90 * HOUR, at_ms: NOW - 2 * HOUR })],
      { bots: [bot({ attention: 5, asks: [{ version: 2, wants: ["network"] }] })] })]);
    expect(ids(sorted(all, NOW).now)).toEqual(["over", "soon", "old", "far", "new", "rights"]);
  });
  it("what was put off and what lies on a node without contact stand apart and are not counted", () => {
    const nodes = [node([hold("H-1"), hold("H-2", { state: "later" })]), node([hold("H-1")], { id: "b", name: "Remote", error: "offline" })];
    const by = sorted(decisionsOf(nodes), NOW);
    expect([ids(by.now), ids(by.later), by.lost.map((d) => d.node)]).toEqual([["H-1"], ["H-2"], ["b"]]);
    expect(waiting(decisionsOf(nodes))).toBe(1);
    expect(noteOf(nodes).alarms.map((a) => [a.kind, a.count])).toEqual([["input", 1]]);
  });
  it("equal ids on two nodes and on two bots stay apart", () => {
    const two = [bot({ attention: 1 }), bot({ id: "bot-2", attention: 1 })];
    const holds = [hold("H-1"), hold("H-1", { bot: "bot-2" })];
    const all = decisionsOf([node(holds, { bots: two }), node(holds, { id: "b", bots: two })]);
    expect(new Set(all.map((d) => d.id)).size).toBe(4);
    expect(all.every((d) => d.hold!.bot === d.botId)).toBe(true);
  });
  it("a hold of a bot that is not in the list makes no row; a settled one neither", () => {
    expect(decisionsOf([node([hold("H-1", { bot: "gone" }), hold("H-2", { state: "spent" })], { bots: [bot()] })])).toEqual([]);
  });
  it("tells its times by this computer's clock", () => {
    const [d] = decisionsOf([node([hold("H-1", { due: NOW })], { skew: 60_000 })]);
    expect([d.at_ms, d.due]).toEqual([NOW - HOUR - 60_000, NOW - 60_000]);
  });
  it("asks in one line, also for a tool that is no shell and for a question", () => {
    expect(askOf(hold("1", { call: { command: "a \\\n   b" } }))).toBe("a \\ b");
    expect(askOf(hold("1", { tool: "mail", call: { to: "a@x" } }))).toBe("mail to: a@x");
    expect(askOf(hold("1", { kind: "question", tool: "", call: { question: "Which\none?" } }))).toBe("Which one?");
  });
  it("what waits for others is no decision", () => {
    const nodes = [node([], { bots: [bot({ waiting: "the deploy" }), bot({ id: "2", queue: { active: 0, max: 1, queued: 0, held: 0, waiting: 2 } }), bot({ id: "3" }), bot({ id: "4", state: "paused", waiting: "x" })] })];
    expect([waitingFor(nodes).map((e) => e.x.bot.id), decisionsOf(nodes)]).toEqual([["2", "bot-1"], []]);
    expect(waitingFor([{ ...nodes[0], error: "offline" }])).toEqual([]);
  });
});

describe("the opened question", () => {
  const seen = decisionsOf([node([hold("H-1")])])[0];
  it("can be answered only while it is what was read", () => {
    expect(blockOf(seen, [node([hold("H-1")])])).toBeNull();
    expect(blockOf(seen, [node([hold("H-1", { state: "later" })])])).toBeNull();
    expect(blockOf(seen, [node([hold("H-1", { seq: 2 })])])).toBe("changed");
    expect(blockOf(seen, [node([hold("H-1")], { bots: [bot({ version: 2 })] })])).toBe("changed");
    expect(blockOf(seen, [node([])])).toBe("gone");
    expect(blockOf(seen, [node([hold("H-1")], { id: "b" })])).toBe("gone");
    expect(blockOf(seen, [node([hold("H-1")], { error: "offline" })])).toBe("lost");
    expect(blockOf(seen, [node([], { bots: [], error: "offline" })])).toBe("lost");
    // The same id on its neighbour is another question.
    expect(blockOf(seen, [node([hold("H-1", { bot: "bot-2" })], { bots: [bot(), bot({ id: "bot-2" })] })])).toBe("gone");
  });
  it("put off comes back at nine in the morning, or on Monday", () => {
    const thursday = new Date(2027, 0, 14, 23, 30).getTime(), monday = new Date(2027, 0, 18, 8, 0).getTime();
    expect(new Date(laterAt("morning", thursday)!)).toEqual(new Date(2027, 0, 15, 9, 0));
    expect(new Date(laterAt("monday", thursday)!)).toEqual(new Date(2027, 0, 18, 9, 0));
    expect(new Date(laterAt("monday", monday)!)).toEqual(new Date(2027, 0, 25, 9, 0));
    expect([laterAt("hour", 0), laterAt("open", 0)]).toEqual([HOUR, null]);
  });
});

describe("a question that is over", () => {
  const open = [node([hold("H-1")])], had = decisionsOf(open), none = new Set<string>();
  it("stays for a minute, and only when its node said that it is gone", () => {
    const s = settle([], had, [node([])], none, 0);
    expect(s.map((x) => [x.d.hold!.id, x.mine])).toEqual([["H-1", false]]);
    expect(settle([], had, [node([])], new Set([had[0].id]), 0)[0].mine).toBe(true);
    expect(settle([], had, [node([], { error: "offline" })], none, 0)).toEqual([]);
    expect(settle([], had, [], none, 0)).toEqual([]);
    expect(settle(s, [], [node([])], none, SETTLED_MS - 1)).toBe(s);
    expect(settle(s, [], [node([])], none, SETTLED_MS)).toEqual([]);
    expect(settle(s, [], open, none, 1)).toEqual([]);
  });
});

describe("telling of a new one", () => {
  const start = () => news(new Map(), [node([hold("H-1")])]);
  it("says nothing of what was there at the start, and each new one once", () => {
    const a = start();
    expect(a.fresh).toEqual([]);
    const two = [node([hold("H-1"), hold("H-2")])], b = news(a.told, two);
    expect(ids(b.fresh)).toEqual(["H-2"]);
    expect(news(b.told, two).fresh).toEqual([]);
  });
  it("a node that went away and came back tells only what is new", () => {
    const a = start(), b = news(a.told, [node([hold("H-1")], { error: "offline" })]);
    expect(b.fresh).toEqual([]);
    expect(ids(news(b.told, [node([hold("H-1"), hold("H-2")])]).fresh)).toEqual(["H-2"]);
  });
  it("one put off is told again when its time has come; a chat's question is told by the chat", () => {
    const a = start(), b = news(a.told, [node([hold("H-1", { state: "later" })])]);
    expect(ids(news(b.told, [node([hold("H-1")])]).fresh)).toEqual(["H-1"]);
    const chat = bot({ id: "c", chat: { pane: "p", asks: true, linked: true, ends_ms: 0 } });
    expect(news(a.told, [node([], { bots: [chat] })]).fresh).toEqual([]);
  });
});
