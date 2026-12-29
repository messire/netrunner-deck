import { describe, expect, it } from "vitest";
import { canBe, dropHead, elidedOf, firstLineOf, hasMarks, headOf, markOf, piecesOf, pictureType, wholeText, withMarks, withoutMarks } from "./elided";
import { settle, shows, taken, unsure, type Pending } from "./pending";
import { subAgents } from "./subagents";
import { ChatBuilder, backgroundTasks, buildChat, maybeSilent, parseLine, spoken, toolSummary, turnFooters, written, type ChatItem } from "./transcript";

const left = (offset = 10, bytes = 5000, kind = "text") => ({ deck_elided: { offset, bytes, kind } });
const line = (o: unknown) => JSON.stringify(o);
const user = (content: unknown, uuid = "u1") => line({ type: "user", uuid, timestamp: "2026-11-16T10:00:00.000Z", message: { role: "user", content } });
const agent = (content: unknown[], uuid = "a1") => line({ type: "assistant", uuid, timestamp: "2026-11-16T10:00:01.000Z", message: { id: `m-${uuid}`, content } });

describe("marks", () => {
  it("only the exact object is one", () => {
    expect(elidedOf(left())).toEqual({ offset: 10, bytes: 5000, kind: "text" });
    for (const v of [null, "x", {}, { deck_elided: null }, { deck_elided: { offset: "1", bytes: 2 } }]) expect(elidedOf(v)).toBeNull();
  });
  it("stand in a text and come out of it", async () => {
    const e = { offset: 10, bytes: 5000, kind: "text" as const };
    const text = `before ${markOf(e)} after`;
    expect(piecesOf(text)).toEqual(["before ", e, " after"]);
    expect(withoutMarks(text)).toBe("before … after");
    expect(await wholeText(text, async (x) => `<${x.offset}>`)).toBe("before <10> after");
    expect(withMarks({ a: [left()], b: 1 })).toEqual({ a: [markOf(e)], b: 1 });
  });
  it("a message with something left out is still known by the rest", () => {
    const long = "x".repeat(5000);
    const text = `start ${markOf({ offset: 1, bytes: 5002, kind: "text" })}`;
    expect(canBe(text, `start ${long}`)).toBe(true);
    expect(canBe(text, `start ${long}${long}`)).toBe(false);
    expect(canBe(text, `other ${long}`)).toBe(false);
  });
  it("pictures by their first bytes", () => {
    expect([pictureType("iVBORw0KGgoAAA"), pictureType("/9j/4AAQ"), pictureType("hello")]).toEqual(["image/png", "image/jpeg", null]);
  });
});

describe("the beginning of a long text", () => {
  const long = (head: string, offset = 1) => ({ deck_elided: { offset, bytes: 40_000, kind: "text", head } });
  const parse = (head: string) => parseLine(user(long(head)));
  it("goes with the mark through lines and out again", async () => {
    const text = markOf(elidedOf(long("one: two\nthree \u{1F600} %"))!);
    expect(text.split("\n")).toHaveLength(1);
    expect(headOf(text)).toBe("one: two\nthree \u{1F600} %");
    expect([firstLineOf(text), withoutMarks(text)]).toEqual(["one: two", "one: two\nthree \u{1F600} %…"]);
    const rest = dropHead(text, 5);
    expect(headOf(rest)).toBe("two\nthree \u{1F600} %");
    expect(await wholeText(rest, async () => "one: two and all")).toBe("two and all");
    expect(headOf(markOf({ offset: 1, bytes: 2, kind: "text", head: "half \ud83d" }))).toBe("half \ufffd");
  });
  it("a character of the user's own is no mark", () => {
    const own = "an icon \uE0D0 of a font";
    expect([hasMarks(own), withoutMarks(own), piecesOf(own)]).toEqual([false, own, [own]]);
    expect(hasMarks("\uE0D0text:1:x\uE0D1")).toBe(false);
  });
  it("says that a task ended", () => {
    expect(parse("<task-notification>\n<task-id>t1</task-id>\n<tool-use-id>u1</tool-use-id>\n<status>failed</status>\n<summary>it went")).toMatchObject([{ kind: "task_note", note: { taskId: "t1", toolUseId: "u1", status: "failed", summary: "it went…" } }, { kind: "seen", ids: ["u1"] }]);
  });
  it("says whose message it is", () => {
    const [b] = parse("[deck:from atlas] please look at") as { kind: string; subtype: string; text: string }[];
    expect([b.kind, b.subtype, headOf(b.text)]).toEqual(["system", "from atlas", "please look at"]);
    expect(piecesOf(b.text)).toMatchObject([{ offset: 1, skip: "[deck:from atlas] ".length }]);
    expect(parse("[deck:worker-events] p1 [fix] turn 2 completed (event e1) and")).toMatchObject([{ kind: "report", note: { event: "e1", worker: "p1" } }, { kind: "system", subtype: "workers" }]);
    expect(parse("This session is being continued from a previous conversation that")).toMatchObject([{ kind: "compact" }]);
  });
  it("says what is not the user's, and how a command begins", () => {
    expect(parse("<local-command-stdout>lots")).toEqual([{ kind: "seen", ids: ["u1"] }]);
    const [b] = parse("<command-name>/review</command-name><command-args>all of") as { text: string }[];
    expect([b.text.startsWith("/review "), withoutMarks(b.text)]).toEqual([true, "/review all of…"]);
  });
  it("an answer to a report, when its quote ends there", () => {
    const [b] = parse("[deck:reply-to e1] x\n> the report\n\nmy words") as { text: string; reply?: { quote: string } }[];
    expect([b.reply?.quote, headOf(b.text)]).toEqual(["the report", "my words"]);
    const [c] = parse("[deck:reply-to e1] x\n> the rep") as { reply?: unknown }[];
    expect(c.reply).toBeUndefined();
  });
});

describe("every reader of a transcript takes an elided string", () => {
  const lines = [
    user([{ type: "text", text: left(1) }, { type: "image", source: { type: "base64", media_type: "image/png", data: left(2, 90000, "image") } }]),
    user(left(3), "u2"),
    agent([{ type: "thinking", thinking: left(4) }, { type: "text", text: left(5) }, { type: "tool_use", id: "t1", name: "Bash", input: { command: left(6), description: left(7) } },
      { type: "tool_use", id: "t2", name: "Agent", input: { prompt: left(8), description: "look" } }, { type: "tool_use", id: "t3", name: "Write", input: left(9) }]),
    user([{ type: "tool_result", tool_use_id: "t1", content: left(11) }], "u3"),
    user([{ type: "tool_result", tool_use_id: "t2", content: [{ type: "text", text: left(12) }, left(13)] }], "u4"),
    line({ type: "system", subtype: "away_summary", content: left(14), uuid: "s1" }),
    line({ type: "ai-title", title: left(15) }),
    line(left(16, 900000, "line")),
    line({ type: "user", uuid: "u5", message: left(17) }),
    line({ type: "assistant", uuid: "a5", message: { id: left(18), content: left(19) } }),
  ];
  it("parses each line alone", () => { for (const l of lines) expect(() => parseLine(l), l).not.toThrow(); });
  it("builds the chat and all that is read off it", () => {
    const builder = new ChatBuilder();
    builder.push(lines.flatMap((l) => parseLine(l)));
    const chat = buildChat(lines.flatMap((l) => parseLine(l)));
    const items = chat.items as ChatItem[];
    expect(items.length).toBeGreaterThan(3);
    expect(() => {
      for (const s of subAgents(items, [])) expect(hasMarks(s.label + s.prompt + s.summary)).toBe(false);
      settle([{ id: "p", text: "x", images: [], files: [], at: 0, state: "queued" } as unknown as Pending], items);
      turnFooters(items); written(items, "some words of the agent");
      for (const it of items) if (it.kind === "assistant") { spoken(it.text); maybeSilent(it.text); }
      for (const it of items) if (it.kind === "tools") for (const c of it.calls) toolSummary(c.name, c.input);
      backgroundTasks(items);
    }).not.toThrow();
  });
});

describe("a message nobody confirmed", () => {
  const sent = (o: Partial<Pending> = {}): Pending => ({ id: "p1", text: "do it", images: [], files: [], at: 1000, state: "sending", ...o }) as Pending;
  it("is marked, unless the chat already said it has it", () => {
    expect(unsure([sent()], "p1")[0].state).toBe("unsure");
    expect(unsure([sent({ state: "taken" })], "p1")[0].state).toBe("taken");
  });
  it("goes once it turns out to have arrived", () => {
    const list = unsure([sent()], "p1");
    expect(taken(list, { uuid: "", text: "do it" })[0].state).toBe("taken");
    const it = { kind: "user", text: "do it", ts: 1500, images: [], files: [] } as unknown as ChatItem;
    expect(shows(it, list[0])).toBe(true);
    expect(settle(list, [it])).toEqual([]);
  });
});
