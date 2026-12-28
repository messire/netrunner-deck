import { describe, expect, it } from "vitest";
import { markOf } from "./elided";
import { withAttachments } from "./attach";
import { createPendings, requestOf, seenAt, setState, settle, shows, taken, unsure, type Pending } from "./pending";
import type { ChatItem } from "./transcript";

const msg = (id: string, text: string, at = 1000, state: Pending["state"] = "queued"): Pending => ({ id, text, images: [], files: [], at, state });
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
    expect(requestOf({ ...m, edit: { key: "u1", at: "a0", head: "> q\n" } })).toEqual({ method: "rewind", params: { ...body, text: `> q\n${body.text}`, at: "a0" } });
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
    expect(taken(list, "go").map((m) => m.state)).toEqual(["taken", "taken"]);
    expect(taken(list, "other")).toBe(list);
  });
});
