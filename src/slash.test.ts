import { describe, expect, it } from "vitest";
import type { HarnessRepo } from "./api";
import { BUILTINS, slashCurrent, slashItems, slashMatches, slashQuery } from "./slash";

const item = (kind: string, name: string, description = "", argument_hint?: string) => ({ kind, name, path: `/${name}.md`, size: 1, mtime_ms: 0, local: false, tags: [], description, argument_hint });
const repos: HarnessRepo[] = [
  { key: "personal", name: "Personal", root: "C:/Users/me/.claude", personal: true, exists: true, items: [item("skill", "copy-profile", "user skill"), item("command", "weekly-report", "user copy", "<period>")] },
  { key: "atlas", name: "Atlas", root: "\\\\?\\C:\\Workspace\\repos\\Atlas", personal: false, exists: true, items: [item("skill", "weekly-report", "project skill"), item("command", "git/sync", "sync"), item("agent", "reviewer")] },
  { key: "atlas-wt", name: "Atlas-wt", root: "C:/Workspace/repos", personal: false, exists: true, items: [item("skill", "outer")] },
];

describe("slashItems", () => {
  it("deepest containing repo first, then personal, then built-ins; project names shadow personal ones", () => {
    const items = slashItems(repos, "C:\\Workspace\\repos\\Atlas\\src");
    expect(items.slice(0, 3).map((i) => [i.name, i.kind, i.source])).toEqual([["weekly-report", "skill", "project"], ["sync", "command", "project:git"], ["copy-profile", "skill", "user"]]);
    expect(items.filter((i) => i.name === "weekly-report")).toHaveLength(1);
    expect(items.some((i) => i.name === "help" && i.kind === "builtin")).toBe(true);
    expect(items.some((i) => i.name === "outer")).toBe(false);
  });
  it("outside every repo: personal + built-ins", () => {
    const items = slashItems(repos, "D:/elsewhere");
    expect(items.map((i) => i.name).slice(0, 2)).toEqual(["copy-profile", "weekly-report"]);
    expect(items.length).toBe(2 + BUILTINS.length);
  });
});

describe("slashQuery / slashMatches", () => {
  it("only a leading /word opens the popup", () => {
    expect(slashQuery("/")).toBe("");
    expect(slashQuery("/ir-fe")).toBe("ir-fe");
    expect(slashQuery("/ir feedback now")).toBeNull();
    expect(slashQuery("hello /ir")).toBeNull();
  });
  it("prefix first, then substring, then description; harness before built-ins", () => {
    const items = slashItems(repos, "C:/Workspace/repos/Atlas");
    expect(slashMatches(items, "ir").map((i) => i.name)).toEqual(["weekly-report", "add-dir"]);
    expect(slashMatches(items, "copy").map((i) => i.name)).toEqual(["copy-profile"]);
    expect(slashMatches(items, "").length).toBe(12);
    expect(slashMatches(items, "zzz")).toEqual([]);
  });
  it("slashCurrent names the typed command and its arguments", () => {
    const items = slashItems(repos, "D:/elsewhere");
    expect(slashCurrent(items, "/weekly-report")).toMatchObject({ item: { name: "weekly-report", args: "<period>" }, args: "" });
    expect(slashCurrent(items, "/weekly-report last week")).toMatchObject({ args: "last week" });
    expect(slashCurrent(items, "/nope x")).toBeNull();
    expect(slashCurrent(items, "plain")).toBeNull();
  });
});
