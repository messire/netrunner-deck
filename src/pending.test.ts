import { describe, expect, it } from "vitest";
import { settle, taken, type Pending } from "./pending";
import type { ChatItem } from "./transcript";

const msg = (id: string, text: string, at = 1000, state: Pending["state"] = "queued"): Pending => ({ id, text, images: [], files: [], at, state });
const user = (key: string, text: string, ts = 1000): ChatItem => ({ kind: "user", key, ts, text, images: [], files: [] });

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
  it("an echo marks the oldest waiting copy as taken", () => {
    const list = [msg("a", "go", 1000, "taken"), msg("b", "go")];
    expect(taken(list, "go").map((m) => m.state)).toEqual(["taken", "taken"]);
    expect(taken(list, "other")).toBe(list);
  });
});
