import { describe, expect, it } from "vitest";
import { markOf } from "./elided";
import { withAttachments } from "./attach";
import { createPendings, newUuid, requestOf, sending, seenAt, setState, settle, shows, taken, unsure, type Pending } from "./pending";
import { buildChat, parseLine, type ChatItem } from "./transcript";
import { quoteHead } from "./reports";

const msg = (id: string, text: string, at = 1000, state: Pending["state"] = "queued"): Pending => ({ id, text, images: [], files: [], at, state });
const echo = (text: string, uuid = "") => ({ uuid, text });
const user = (key: string, text: string, ts = 1000): ChatItem => ({ kind: "user", key, ts, text, images: [], files: [] });

describe("sent again", () => {
  const file = { id: "f", name: "a.txt", size: 1, sent: 1, path: "/up/a.txt" };
  const m: Pending = { ...msg("a", "look"), images: ["data:image/png;base64,AAAA"], files: ["a.txt"], attached: [file] };
  const body = { text: withAttachments("look", ["/up/a.txt"]), images: [{ media_type: "image/png", data: "AAAA" }] };
  it("goes with its pictures and files, whatever became of it", () => {
    expect(requestOf(m)).toEqual({ method: "send", params: body });
    expect(requestOf(unsure([{ ...m, state: "sending" }], "a")[0])).toEqual({ method: "send", params: body });
  });
  it("an edit stays an edit", () => {
    expect(requestOf({ ...m, edit: { key: "u1", at: "a0", reply: { head: "> q\n", quote: "q" } } })).toEqual({ method: "rewind", params: { ...body, text: `> q\n\n${body.text}`, at: "a0" } });
    expect(requestOf({ ...m, edit: { key: "u1", at: null } }).params.at).toBe("");
  });
  it("is known by a text left out with its file list", () => {
    const long = { ...m, text: "x".repeat(40_000) };
    const all = withAttachments(long.text, ["/up/a.txt"]);
    const it_ = { ...user("u", markOf({ offset: 1, bytes: JSON.stringify(all).length, kind: "text", head: all.slice(0, 512) })), images: [] };
    expect([shows(it_, long), shows(it_, { ...long, text: "y".repeat(40_000) })]).toEqual([true, false]);
  });
});

describe("pending messages", () => {
  it("stay until the transcript has them", () => {
    const list = [msg("a", "hello there")];
    expect(settle(list, [])).toBe(list);
    expect(settle(list, [user("u1", "hello   there")])).toEqual([]);
  });
  it("an older copy of the same text does not count", () => {
    const list = [msg("a", "again", 100_000)];
    expect(settle(list, [user("u1", "again", 1000)])).toHaveLength(1);
  });
  it("the same text sent twice waits for two copies", () => {
    const list = [msg("a", "go"), msg("b", "go")];
    expect(settle(list, [user("u1", "go")]).map((m) => m.id)).toEqual(["b"]);
  });
  it("the first copy stays the first one's, however often the transcript is looked at", () => {
    const one = [user("u1", "go")];
    const left = settle([msg("a", "go"), msg("b", "go")], one);
    expect(settle(left, one)).toBe(left);
    expect(settle(left, [...one, user("u2", "go", 1200)])).toEqual([]);
  });
  it("a turn that was there when it was sent is not it", () => {
    const there = [user("u0", "go", 100), user("u1", "go", 9000)];
    const m = { ...msg("b", "go", 10_000), seen: seenAt(there, 10_000) };
    expect(m.seen).toEqual(["u1"]);
    expect(settle([m], there)).toHaveLength(1);
    expect(settle([m], [...there, user("u2", "go", 10_100)])).toEqual([]);
  });
  it("an edit is not the message it stands in place of", () => {
    const m: Pending = { ...msg("a", "fix it"), edit: { key: "u1", at: "a0" } };
    const old = [user("u1", "please fix it now")];
    expect(settle(settle([m], old), old)).toEqual([m]);
    expect(settle([m], [user("u2", "fix it")])).toEqual([]);
  });
  it("what becomes of one reaches its pane from anywhere, and no other", () => {
    const book = createPendings();
    book.change("p1", (l) => [...l, msg("a", "go", 1000, "sending")]);
    const other = book.of("p2");
    book.change("p1", (l) => unsure(l, "a"));
    expect([book.of("p1").map((m) => m.state), book.of("p2")]).toEqual([["unsure"], []]);
    book.change("p1", (l) => setState(l, "a", "failed", "no"));
    expect(book.of("p1")[0]).toMatchObject({ state: "failed", error: "no" });
    book.change("p1", () => []);
    expect(book.of("p1")).toBe(other);
  });
  it("an echo marks the oldest waiting copy as taken", () => {
    const list = [msg("a", "go", 1000, "taken"), msg("b", "go")];
    expect(taken(list, echo("go")).map((m) => m.state)).toEqual(["taken", "taken"]);
    expect(taken(list, echo("other"))).toBe(list);
  });
});

describe("a message and its uuid", () => {
  const named = (id: string, text: string, o: Partial<Pending> = {}): Pending => ({ ...msg(id, text), uuid: `uuid-${id}`, ...o });
  it("goes with it, the same one when it is sent again; an edit gets a new one", () => {
    expect(newUuid()).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
    const lost = named("a", "go", { state: "unsure", silent: true, given: { host: "h1" }, error: "x" });
    const again = sending(lost, () => "new");
    expect(again).toEqual({ ...named("a", "go"), state: "sending" });
    expect(requestOf(again).params.uuid).toBe("uuid-a");
    expect(requestOf(sending({ ...lost, edit: { key: "u1", at: null } }, () => "new"))).toMatchObject({ method: "rewind", params: { uuid: "new" } });
  });
  it("is found by it whatever the text, the clock or the kind of its line", () => {
    const m = named("a", "go", { at: 900_000, seen: ["uuid-a"] });
    expect(settle([m], [user("uuid-a", "something else", 1)])).toEqual([]);
    expect(settle([m], [{ ...user("q1", "go"), sent: "uuid-a" } as ChatItem])).toEqual([]);
    expect(settle([m], [], (u) => u === "uuid-a")).toEqual([]);
  });
  it("another message that has its words does not stand for one that is lost", () => {
    const lost = named("a", "go");
    for (const text of ["go on with it", "let it go", "first\ngo on"]) expect(settle([lost], [user("u9", text)])).toEqual([lost]);
    expect(taken([lost], echo("let it go"))).toEqual([lost]);
  });
  it("of two alike the one that arrived goes, not the older one", () => {
    const list = [named("a", "go"), named("b", "go")];
    expect(taken(list, echo("go", "uuid-b")).map((m) => m.state)).toEqual(["queued", "taken"]);
    const left = settle(list, [user("uuid-b", "go")]);
    expect(left.map((m) => m.id)).toEqual(["a"]);
    // The echo of the other, heard again with a new snapshot, is not this one's.
    expect(taken(left, echo("go", "uuid-b"))).toBe(left);
  });
  it("two that waited and were taken as one are both there; one of them alone is not guessed", () => {
    const list = [named("a", "first"), named("b", "second\nline")];
    const one = [user("u5", "first\nsecond\nline")];
    expect(settle(list, one)).toEqual([]);
    expect(settle([list[0]], one)).toEqual([list[0]]);
    expect(settle([{ ...list[0], state: "taken" }], one)).toEqual([]);
    expect(taken(list, echo("first\nsecond\nline")).map((m) => m.state)).toEqual(["taken", "taken"]);
  });
  it("a picture alone is not found in any other message", () => {
    const m = { ...named("a", ""), images: ["data:x"] };
    expect(taken([m], echo("hello"))).toEqual([m]);
    expect(settle([m], [{ ...user("u1", "hello"), images: ["blob:1"] } as ChatItem])).toEqual([m]);
    expect(settle([m], [{ ...user("u1", ""), images: ["blob:1"] } as ChatItem])).toEqual([]);
  });
});

describe("a host that knows messages by their uuid", () => {
  const mine = (o: Partial<Pending> = {}): Pending => ({ ...msg("a", "yes"), uuid: "uuid-a", given: { host: "h1" }, ...o });
  it("another client's same words are not the message that was lost", () => {
    for (const m of [mine(), mine({ given: undefined })]) {
      expect(settle([m], [user("other", "yes")], undefined, "h1")).toEqual([m]);
      expect(taken([m], echo("yes", "other"), "h1")).toEqual([m]);
    }
    expect(settle([mine()], [user("uuid-a", "yes")], undefined, "h1")).toEqual([]);
  });
  it("words still count for one of the host before, and for one that was taken", () => {
    const old = mine({ given: { host: "h0" } });
    expect(settle([old], [user("other", "yes")], undefined, "h1")).toEqual([]);
    expect(taken([old], echo("yes", "other"), "h1")[0].state).toBe("taken");
    expect(settle([mine({ state: "taken" })], [user("other", "yes")], undefined, "h1")).toEqual([]);
  });
  it("those that went in together are there, under the uuid of one of them", () => {
    const list = [mine(), { ...mine(), id: "b", uuid: "uuid-b", text: "and that" }], text = "yes\nand that";
    expect(settle(list, [user("uuid-a", text)], undefined, "h1")).toEqual([]);
    expect(taken(list, echo(text, "uuid-b"), "h1").map((m) => m.state)).toEqual(["taken", "taken"]);
  });
  it("is kept by pane", () => {
    const book = createPendings();
    book.named("p", "h1");
    expect([book.names("p"), book.names("q")]).toEqual(["h1", ""]);
  });
});

it("what Claude Code puts there itself is not a message without words", () => {
  const picture = { ...msg("a", ""), images: ["data:x"] };
  for (const text of ["<task-notification>x</task-notification>", "<system-reminder>x</system-reminder>"]) expect(taken([picture], echo(text, "u"))).toEqual([picture]);
  expect(taken([picture], echo("", "u"))[0].state).toBe("taken");
});

describe("an answer to a message of the chat (#145)", () => {
  const reply = { message: "m1@1", session: "s1", by: "assistant" as const, at: 0, quote: "Plan A" };
  const m: Pending = { ...msg("a", "yes"), reply, session: "s1" };
  const head = quoteHead(reply);
  const shown = (words: string): ChatItem => ({ ...user("u1", words), reply: { head, quote: "Plan A" } }) as ChatItem;
  it("has its quote once, however often it is sent", () => {
    expect(requestOf(m).params.text).toBe(`${head}yes`);
    expect(requestOf(sending(setState([m], "a", "failed", "no")[0])).params.text).toBe(`${head}yes`);
  });
  it("of an answer that was only a picture, the words of its edit do not join the quote", () => {
    const [it_] = buildChat(parseLine(JSON.stringify({ type: "user", uuid: "u1", message: { content: [{ type: "text", text: head.trimEnd() }, { type: "image", source: { type: "url", url: "x" } }] } }))).items;
    const was = it_.kind === "user" ? it_.reply : undefined;
    expect(requestOf({ ...msg("a", "hello"), edit: { key: "u1", at: null, reply: was } }).params.text).toBe(`${head}hello`);
  });
  it("goes with its files behind the words, and is found with them", () => {
    const f: Pending = { ...m, files: ["a.txt"], attached: [{ id: "f", name: "a.txt", size: 1, sent: 1, path: "/up/a.txt" }] };
    const text = String(requestOf(f).params.text);
    expect(text).toBe(`${head}${withAttachments("yes", ["/up/a.txt"])}`);
    expect(settle([f], buildChat(parseLine(JSON.stringify({ type: "user", uuid: "u1", message: { content: text } }))).items)).toEqual([]);
  });
  it("is told from the same word said alone", () => {
    expect([shows(shown("yes"), m), shows(user("u1", "yes"), m), shows(shown("yes"), msg("b", "yes"))]).toEqual([true, false, false]);
    expect(taken([m], echo("yes"))).toEqual([m]);
    expect(taken([m], echo(`${head}yes`))[0].state).toBe("taken");
  });
  it("is found when it was taken together with another", () => {
    const list = [m, msg("b", "and this")];
    expect(settle(list, [shown("yes\nand this")])).toEqual([]);
  });
  it("is found when the page left it out, its quote within the known beginning or not", () => {
    for (const quote of ["Короткая", "Длинная цитата. ".repeat(4000)]) {
      const long: Pending = { ...m, text: "слово ".repeat(8000), reply: { ...reply, quote } };
      const all = String(requestOf(long).params.text);
      const line = JSON.stringify({ type: "user", uuid: "u9", message: { content: { deck_elided: { offset: 1, bytes: new TextEncoder().encode(JSON.stringify(all)).length, kind: "text", head: all.slice(0, 512) } } } });
      const [it_] = buildChat(parseLine(line)).items;
      expect([shows(it_, long), shows(it_, { ...long, reply: undefined })]).toEqual([true, false]);
    }
  });
});
