import { expect, it } from "vitest";
import type { GitSync } from "./api";
import { syncAfter, syncAt, type SyncTable } from "./gitSync";

const at = (behind: number): GitSync => ({ behind, ahead: 0, dirty: false });
const NONE: SyncTable = new Map();
const PATH = "/home/me/work/atlas";

it("two nodes with the same path show each its own counts", () => {
  const t = syncAfter(NONE, new Map([["a", { [PATH]: at(1) }], ["b", { [PATH]: at(5) }]]));
  expect(syncAt(t, "a", PATH)?.behind).toBe(1);
  expect(syncAt(t, "b", PATH)?.behind).toBe(5);
  expect(syncAt(t, "c", PATH)).toBeUndefined();
});
it("a node that fails keeps its last counts and changes none of another", () => {
  const was = syncAfter(NONE, new Map([["a", { [PATH]: at(1) }], ["b", { [PATH]: at(5) }]]));
  const t = syncAfter(was, new Map([["a", null], ["b", { [PATH]: at(0) }]]));
  expect(syncAt(t, "a", PATH)?.behind).toBe(1);
  expect(syncAt(t, "b", PATH)?.behind).toBe(0);
  expect(syncAfter(NONE, new Map([["a", null]])).size).toBe(0);
});
it("a closed repository and a node that left are gone", () => {
  const was = syncAfter(NONE, new Map<string, Record<string, GitSync>>([["a", { [PATH]: at(1), "/home/me/notes": at(2) }], ["b", { [PATH]: at(5) }]]));
  const t = syncAfter(was, new Map([["a", { "/home/me/notes": at(2) }]]));
  expect(syncAt(t, "a", PATH)).toBeUndefined();
  expect(syncAt(t, "a", "/home/me/notes")?.behind).toBe(2);
  expect([...t.keys()]).toEqual(["a"]);
});
it("two folders that differ by letter case alone keep their own counts, in whatever order they come", () => {
  const answer = { "/work/App": at(1), "/work/app": at(5) };
  for (const part of [answer, Object.fromEntries(Object.entries(answer).reverse())]) {
    const t = syncAfter(NONE, new Map([["a", part]]));
    expect([syncAt(t, "a", "/work/App")?.behind, syncAt(t, "a", "/work/app")?.behind]).toEqual([1, 5]);
  }
});
it("a Windows path is found however it is written", () => {
  const t = syncAfter(NONE, new Map([["a", { "\\\\?\\C:\\Temp\\Atlas": at(3) }]]));
  for (const p of ["C:\\Temp\\Atlas", "C:/Temp/Atlas/", "c:\\temp\\\\atlas", "\\\\?\\C:\\Temp\\Atlas"]) expect(syncAt(t, "a", p)?.behind).toBe(3);
});
