import { describe, expect, it } from "vitest";
import { actionsOf, afterReply, attemptOf, eventsOf, quoteLine, reasonOf, repliesUnder, withReply, type Report, type ReplyDraft, type ReplyDrafts } from "./reports";
import { ChatBuilder, parseLine, type ChatItem } from "./transcript";

const report = (o: Partial<Report> = {}): Report => ({ run: "s1", title: "Тесты CI", state: "open", restorable: false, pane_id: "w1:p4", turn: 1, type: "completed", at: 0, ...o });
const draft = (event: string, o: Partial<ReplyDraft> = {}): ReplyDraft => ({ event, quote: "q", own: false, ...o });
const M = "w1:p1";

describe("what a report offers (#58, #59)", () => {
  it("open: reply, open, close; closed: only restore, when its conversation is still there", () => {
    expect(actionsOf(report())).toEqual({ reply: true, open: true, close: true, restore: false });
    expect(actionsOf(report({ state: "closed", pane_id: null, restorable: true }))).toEqual({ reply: false, open: false, close: false, restore: true });
    expect(actionsOf(report({ state: "closed", pane_id: null }))).toMatchObject({ restore: false });
  });
  it("not answering now: its tab can be opened, nothing is sent to it or closed", () => {
    expect(actionsOf(report({ state: "offline" }))).toEqual({ reply: false, open: true, close: false, restore: false });
  });
  it("a report the server knows no run for offers nothing", () => {
    expect(actionsOf(undefined)).toEqual({ reply: false, open: false, close: false, restore: false });
  });
});

describe("the answer being written (#58)", () => {
  it("is bound to the event: two runs of one title stay apart, A → B → A", () => {
    let all: ReplyDrafts = withReply({}, M, draft("a/1"));
    all = withReply(all, M, draft("b/1"));
    expect(all[M].event).toBe("b/1");
    all = withReply(all, M, draft("a/1"));
    expect(all[M].event).toBe("a/1");
    expect(withReply(all, M, null)).toEqual({});
  });
  it("delivered: the chat sends to its own run again; another chat's answer is untouched", () => {
    const all = withReply(withReply({}, M, draft("a/1")), "w1:p9", draft("c/1"));
    expect(afterReply(all, M, all[M])).toEqual({ "w1:p9": draft("c/1") });
  });
  it("not delivered: stays bound, with the reason, and the same answer keeps its id", () => {
    const sent = draft("a/1", { tried: { id: "r1", body: "да" } });
    const all = afterReply(withReply({}, M, draft("a/1")), M, sent, "closed");
    expect(all[M]).toMatchObject({ event: "a/1", error: "closed", tried: { id: "r1" } });
    expect(attemptOf(all[M], "да", () => "r2").id).toBe("r1");
    expect(attemptOf(all[M], "нет", () => "r2").id).toBe("r2");
  });
  it("an answer to B begun while A's was on its way is left alone", () => {
    const all = withReply({}, M, draft("b/1"));
    expect(afterReply(all, M, draft("a/1"))).toBe(all);
    expect(afterReply(all, M, draft("a/1"), "closed")).toBe(all);
  });
  it("says the server's reason without its code; quotes in one line", () => {
    expect(reasonOf(new Error("the server refused deck.agent.reply: the run is closed"))).toBe("the run is closed");
    expect(quoteLine("## Готово\n\n- `a`: **да**")).toBe("Готово - a: да");
  });
});

describe("reports in the feed", () => {
  const user = (uuid: string, content: string) => JSON.stringify({ type: "user", uuid, message: { content } });
  const says = (id: string) => JSON.stringify({ type: "assistant", uuid: id, message: { id, content: [{ type: "text", text: "x" }] } });
  const signal = (uuid: string, body: string) => user(uuid, `[deck:worker-events] ${body}. Read a turn with: deck-server work result ID --turn N`);
  const chat = (...lines: string[]) => { const c = new ChatBuilder(); for (const l of lines) c.push(parseLine(l)); return c.state(); };
  const about = (s: ReturnType<typeof chat>) => s.items.flatMap((i) => (i.kind === "assistant" ? [i.about] : []));

  it("the owner's words after one run's report belong to it, until the user speaks", () => {
    const s = chat(signal("1", "w1:p4 [A] turn 1 completed (event a/1)"), says("m1"), user("2", "ok"), says("m2"));
    expect(about(s)).toEqual(["a/1", undefined]);
    expect(eventsOf(s.items)).toEqual(["a/1"]);
  });
  it("a summary of several runs belongs to none; each run still has its own report", () => {
    const s = chat(signal("1", "w1:p4 [T] turn 1 completed (event a/1); w1:p5 [T] turn 2 failed (event b/2)"), says("m1"));
    expect(about(s)).toEqual([undefined]);
    expect(eventsOf(s.items)).toEqual(["a/1", "b/2"]);
    expect(new Set(s.items.map((i) => i.key)).size).toBe(3);
  });
  it("A → B → C → A: every message follows its own report", () => {
    const one = (id: string, w: string, e: string) => [signal(id, `${w} turn 1 completed (event ${e})`), says(`m${id}`)];
    expect(about(chat(...one("1", "p4", "a/1"), ...one("2", "p5", "b/1"), ...one("3", "p6", "c/1"), ...one("4", "p4", "a/2")))).toEqual(["a/1", "b/1", "c/1", "a/2"]);
  });
  it("an answer to a report is read back as the user's words, with what it answered", () => {
    const [b] = parseLine(user("1", "[deck:reply-to a/1 turn 1] The user answers your message:\n> Открыть PR?\n> Да или нет\n\nДа, открывай"));
    expect(b).toMatchObject({ kind: "user", text: "Да, открывай", reply: { quote: "Открыть PR?\nДа или нет" } });
  });
});

describe("the user's answers in the owner's chat", () => {
  const item = (kind: "report" | "assistant", key: string, ts: number, event = "") => ({ kind, key, ts, note: { event } }) as unknown as ChatItem;
  const items = [item("report", "r1", 10, "a/1"), item("assistant", "m1", 20), item("report", "r2", 30, "b/1"), item("assistant", "m2", 40)];
  const rep = (...replies: { text: string; at: number }[]) => ({ replies: replies.map((r) => ({ ...r, quote: "" })) }) as unknown as Report;
  const placed = (all: Record<string, Report>) => [...repliesUnder(items, all)].map(([k, l]) => [k, l.map((r) => r.text)]);
  it("stand at their time, not under the report they answer", () => {
    expect(placed({ "a/1": rep({ text: "late", at: 50 }, { text: "early", at: 21 }), "b/1": rep({ text: "mid", at: 45 }) }))
      .toEqual([["m1", ["early"]], ["m2", ["mid", "late"]]]);
  });
  it("never over their report, and not at all while it is not loaded", () => {
    expect(placed({ "b/1": rep({ text: "x", at: 5 }), "z/1": rep({ text: "y", at: 50 }) })).toEqual([["r2", ["x"]]]);
  });
  it("stay the same objects when the reports are read again", () => {
    const known = new Map();
    const one = repliesUnder(items, { "a/1": rep({ text: "t", at: 50 }) }, known).get("m2")![0];
    expect(repliesUnder(items, { "a/1": rep({ text: "t", at: 50 }) }, known).get("m2")![0]).toBe(one);
  });
});
