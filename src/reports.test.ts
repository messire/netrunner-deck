import { describe, expect, it } from "vitest";
import { actionsOf, afterReply, attemptOf, eventsOf, handedIn, quoteLine, reasonOf, repliesUnder, runsSeen, stillFailed, withReply, type Report, type RunFailures, type ReplyDraft, type ReplyDrafts, headOfReply, messageId, quotable, quoteHead, type LocalReply, type ReportReply } from "./reports";
import type { Tree } from "./api";
import { ChatBuilder, parseLine, type ChatItem, buildChat } from "./transcript";

const report = (o: Partial<Report> = {}): Report => ({ run: "s1", title: "Тесты CI", state: "open", restorable: false, pane_id: "w1:p4", turn: 1, type: "completed", at: 0, ...o });
const draft = (event: string, o: Partial<ReportReply> = {}): ReportReply => ({ event, quote: "q", own: false, ...o });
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

describe("a run that changes elsewhere (#59)", () => {
  const tree = (panes: string[]) => ({
    roles: panes.map((pane_id) => ({ pane_id, main: false, started_by: M })),
    panes: [M, ...panes].map((pane_id) => ({ pane_id, tab_id: `t:${pane_id}`, label: null })),
    tabs: [M, ...panes].map((id) => ({ tab_id: `t:${id}`, label: id })),
  }) as unknown as Pick<Tree, "roles" | "panes" | "tabs">;
  const two = (state: Report["state"], pane_id: string | null) => ({
    "a/1": report({ run: "a", state, pane_id, restorable: true }), "a/2": report({ run: "a", turn: 2, state, pane_id, restorable: true }),
    "b/1": report({ run: "b", pane_id: "w1:p5" }),
  });

  it("closed from its own tab: the reports are asked about again, and all of them offer RESTORE RUN only", () => {
    const open = two("open", "w1:p4");
    const before = runsSeen(tree(["w1:p4", "w1:p5"]), M, open);
    expect(runsSeen(tree(["w1:p4", "w1:p5"]), M, open)).toBe(before);
    expect(runsSeen(tree(["w1:p5"]), M, open)).not.toBe(before);
    const now = two("closed", null);
    for (const e of ["a/1", "a/2"] as const) expect(actionsOf(now[e])).toEqual({ reply: false, open: false, close: false, restore: true });
    expect(actionsOf(now["b/1"])).toMatchObject({ reply: true, close: true });
  });
  it("a tab of a run that is not this chat's changes nothing", () => {
    const mine = { "a/1": report({ run: "a" }) };
    const t = tree(["w1:p4"]), other = { ...t, panes: [...t.panes, { pane_id: "w2:p1", tab_id: "x" }] } as typeof t;
    expect(runsSeen(other, M, mine)).toBe(runsSeen(t, M, mine));
  });

  const failed = (doing: "closing" | "restoring"): RunFailures => ({ a: { doing, why: "link down" } });
  it("CLOSE RUN with the server away: the reason stays while the run is open or silent, and goes once it is closed after all", () => {
    const f = failed("closing");
    expect(stillFailed(f, two("open", "w1:p4"))).toBe(f);
    expect(stillFailed(f, two("offline", "w1:p4"))).toBe(f);
    expect(stillFailed(f, two("closed", null))).toEqual({});
    // Nothing known of the run: nothing to take back.
    expect(stillFailed(f, {})).toBe(f);
  });
  it("RESTORE RUN with the server away: the same the other way round; another run's failure is left alone", () => {
    const f: RunFailures = { ...failed("restoring"), b: { doing: "closing", why: "refused" } };
    expect(stillFailed(f, two("closed", null))).toBe(f);
    expect(stillFailed(f, two("open", "w1:p9"))).toEqual({ b: { doing: "closing", why: "refused" } });
  });
});

describe("the answer being written (#58)", () => {
  it("is bound to the event: two runs of one title stay apart, A → B → A", () => {
    let all: ReplyDrafts = withReply({}, M, draft("a/1"));
    all = withReply(all, M, draft("b/1"));
    expect((all[M] as ReportReply).event).toBe("b/1");
    all = withReply(all, M, draft("a/1"));
    expect((all[M] as ReportReply).event).toBe("a/1");
    expect(withReply(all, M, null)).toEqual({});
  });
  it("delivered: the chat sends to its own run again; another chat's answer is untouched", () => {
    const all = withReply(withReply({}, M, draft("a/1")), "w1:p9", draft("c/1"));
    expect(afterReply(all, M, all[M] as ReportReply)).toEqual({ "w1:p9": draft("c/1") });
  });
  it("not delivered: stays bound, with the reason, and the same answer keeps its id", () => {
    const sent = draft("a/1", { tried: { id: "r1", body: "да" } });
    const all = afterReply(withReply({}, M, draft("a/1")), M, sent, "closed");
    expect(all[M]).toMatchObject({ event: "a/1", error: "closed", tried: { id: "r1" } });
    expect(attemptOf(all[M] as ReportReply, "да", () => "r2").id).toBe("r1");
    expect(attemptOf(all[M] as ReportReply, "нет", () => "r2").id).toBe("r2");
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

describe("work handed on", () => {
  const user = (key: string, ts: number): ChatItem => ({ kind: "user", key, ts, text: "x", images: [], files: [] });
  const says = (key: string, ts: number, o: object = {}): ChatItem => ({ kind: "assistant", key, ts, text: "x", msgId: key, summary: false, ...o });
  const handed = (run: string, at: number, o: Partial<Report> = {}) => report({ run, at, type: "handed", ...o });
  const got = (items: ChatItem[], reports: Record<string, Report>, left?: Set<string>) => Object.fromEntries(handedIn(items, reports, left));

  it("the message that tells of it leads to each run, before any report", () => {
    const items = [user("u1", 10), says("m1", 15), says("m2", 30), user("u2", 40), says("m3", 50)];
    expect(got(items, { "a/h": handed("a", 20), "b/h": handed("b", 21), "a/1": report({ at: 45 }) })).toEqual({ m2: ["a/h", "b/h"] });
    expect(got(items, { "a/h": handed("a", 41), "b/h": handed("b", 12) }, new Set(["m1"]))).toEqual({ m2: ["b/h"], m3: ["a/h"] });
  });
  it("a run given work twice in a turn stands once, by the later one", () => {
    expect(got([user("u1", 10), says("m1", 30)], { "a/h1": handed("a", 11), "a/h2": handed("a", 12) })).toEqual({ m1: ["a/h2"] });
  });
  it("nothing told of it in that turn, or only a report's turn did, or it is not loaded: no other message gets it", () => {
    const h = { "a/h": handed("a", 20) };
    expect(got([user("u1", 10), user("u2", 30), says("m1", 40)], h)).toEqual({});
    expect(got([user("u1", 10), says("m1", 40, { after: "r:1" })], h)).toEqual({});
    expect(got([user("u1", 25), says("m1", 40)], h)).toEqual({});
    expect(got([], h)).toEqual({});
  });
  it("an answer given there stands in the feed at its time", () => {
    const items = [user("u1", 10), says("m1", 30), user("u2", 60)];
    const under = (at: number, feed = items) => [...repliesUnder(feed, { "a/h": handed("a", 20, { replies: [{ text: "и тесты", quote: "x", at }] }) })].map(([k, l]) => [k, l[0].event]);
    expect(under(40)).toEqual([["m1", "a/h"]]);
    expect(under(70)).toEqual([["u2", "a/h"]]);
    expect(under(40, [user("u2", 60)])).toEqual([]);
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

describe("an answer to a message of the chat itself (#145)", () => {
  const user = (uuid: string, content: string) => JSON.stringify({ type: "user", uuid, message: { content } });
  const at = Date.parse("2026-12-28T18:32:05.120Z");
  const d = (quote: string, o: Partial<LocalReply> = {}): LocalReply => ({ message: "m1@1", session: "s1", by: "assistant", at, quote, ...o });
  const read = (text: string) => buildChat(parseLine(user("1", text))).items[0];
  it("the quote goes whole, before the user's words, and is read back as it was", () => {
    for (const [quote, by, words] of [["one\n\n  two", "assistant", "yes"], ["> old\n```\n# x\n```", "user", "> mine\n\nmore"], ["[deck:details]\nx", "assistant", "ok"], ["x".repeat(5000), "user", "-"]] as const) {
      const head = quoteHead(d(quote, { by }));
      expect(read(head + words)).toMatchObject({ kind: "user", text: words, reply: { head, quote, by, at } });
    }
    expect(read(quoteHead(d("a\r\nb\rc")) + "x")).toMatchObject({ reply: { quote: "a\nb\nc" } });
  });
  it("without a known time none is said", () => {
    expect(quoteHead(d("a", { at: 0 }))).toMatch(/^\[deck:reply-to message by=assistant\] /);
    expect(headOfReply(d("a", { at: 0 }))).not.toHaveProperty("at");
  });
  it("only words of the user and the agent can be answered; an answer to an answer quotes that one only", () => {
    const kinds = [read(quoteHead(d("first")) + "second"), ...buildChat([
      ...parseLine(user("2", "[deck:worker-events] p4 turn 1 completed (event a/1)")),
      ...parseLine(JSON.stringify({ type: "assistant", uuid: "a2", message: { id: "m2", content: [{ type: "thinking", thinking: "hm" }, { type: "text", text: "done" }] } })),
    ]).items, read("[Request interrupted by user]")];
    expect(kinds.map((it) => quotable(it))).toEqual([true, false, false, true, false]);
    const it_ = kinds[0];
    expect(quoteHead(d(it_.kind === "user" ? it_.text : ""))).not.toContain("first");
  });
  it("two messages of one text are two; a report's answer that ends meanwhile leaves it alone", () => {
    const [a, b] = buildChat([...parseLine(user("1", "go")), ...parseLine(user("2", "go"))]).items;
    expect(messageId(a)).not.toBe(messageId(b));
    const all = withReply({}, M, d("a"));
    expect(afterReply(all, M, draft("a/1"))).toBe(all);
  });
});
