import { describe, expect, it } from "vitest";
import exported from "../server/fixtures/orch/deck.role.export.json";
import learnedSample from "../server/fixtures/orch/deck.learn.show.json";
import list from "../server/fixtures/orch/deck.role.list.json";
import learnList from "../server/fixtures/orch/deck.learn.list.json";
import shown from "../server/fixtures/orch/deck.role.show.json";
import type { Learned, LearnedShort, LearnedShow, Role, RoleShort } from "./catalog";
import { EMPTY_ROLE, badLimit, changedRole, childrenOf, fieldsOf, goodId, idFrom, isCut, isMoved, learnedOut, matchLearned, matchRoles, parseRole, statsOf, stepWith } from "./catalogRules";

const roles = list.result.roles as RoleShort[], role = shown.result.version.body as unknown as Role;
const all = { words: "", origin: "" as const, away: false };

describe("finding in the catalogue (#142)", () => {
  it("by any words, by who made it; what is put away only when asked for", () => {
    expect(matchRoles(roles, all).map((r) => r.id)).toEqual(["reviewer", "reviewer-sql"]);
    expect(matchRoles(roles, { ...all, away: true }).map((r) => r.id)).toContain("analyst");
    expect(matchRoles(roles, { ...all, words: "SQL queries" }).map((r) => r.id)).toEqual(["reviewer-sql"]);
    expect(matchRoles(roles, { ...all, origin: "agent" }).map((r) => r.id)).toEqual(["reviewer-sql"]);
  });
  it("what was learned by its signs and folder", () => {
    const items = learnList.result.items as LearnedShort[];
    expect(matchLearned(items, { words: "enoent acme", away: false }).map((x) => x.item.id)).toEqual(["stale-build-cache"]);
    expect(matchLearned(items.map((x) => ({ ...x, item: { ...x.item, tombstone: true } })), { words: "", away: false })).toEqual([]);
  });
  it("tells who takes from a role, and how each version did", () => {
    expect(childrenOf(roles, "reviewer").map((r) => r.id)).toEqual(["reviewer-sql"]);
    const u = (version: number, ok: boolean) => ({ task: "t", version, ok, at_ms: 0 });
    expect(statsOf([u(1, true), u(2, false), u(2, true)])).toEqual([{ version: 2, used: 2, ok: 1 }, { version: 1, used: 1, ok: 1 }]);
  });
});

describe("a role in fields", () => {
  it("only what was changed goes out", () => {
    const f = fieldsOf(role);
    expect(changedRole(role, f)).toEqual({});
    expect(changedRole(role, { ...f, purpose: "Reviews" })).toEqual({ purpose: "Reviews" });
    expect(changedRole(role, { ...f, minutes: "" }).limits).toEqual({ ...role.limits, minutes: null });
    expect(changedRole(EMPTY_ROLE, { ...fieldsOf(EMPTY_ROLE), purpose: "x", parent: "reviewer" })).toEqual({ purpose: "x", parent: "reviewer" });
  });
  it("text with space at its ends is no change by itself", () => expect(changedRole({ ...role, instructions: "Read.\n" }, fieldsOf({ ...role, instructions: "Read.\n" }))).toEqual({}));
  it("refuses a limit that is no whole number above 0, and a short name with other characters", () => {
    const f = fieldsOf(role);
    expect([badLimit(f), badLimit({ ...f, tokens: "1.5" }), badLimit({ ...f, workers: "0" }), badLimit({ ...f, minutes: "1e3" })]).toEqual([null, "tokens", "workers", "minutes"]);
    expect([goodId("reviewer-sql"), goodId("../x"), goodId(""), idFrom("Reviewer of SQL!")]).toEqual([true, false, false, "reviewer-of-sql"]);
  });
  it("brings in only what was handed out as a role", () => {
    expect(parseRole(JSON.stringify(exported.result))?.id).toBe("reviewer");
    for (const bad of ["", "{}", "null", "[1]", JSON.stringify({ ...exported.result, format: "deck-role/2" }), JSON.stringify({ format: "deck-role/1", id: "x", title: "x" })]) expect(parseRole(bad), bad).toBeNull();
  });
});

describe("a learned item in fields", () => {
  const item = learnedSample.result.version.body as unknown as Learned, step = item.steps[0];
  it("a changed command loses its proof, the old one brings it back, other words keep it", () => {
    const changed = stepWith(step, { command: "npm run other" }, step);
    expect(changed.call).toBeNull();
    expect(stepWith(changed, { command: step.command! }, step).call).toEqual(step.call);
    expect(stepWith(step, { text: "Clear it" }, step).call).toEqual(step.call);
    expect(stepWith({ text: "", command: null, call: null }, { command: "x" }).call).toBeNull();
  });
  it("without a command its words are what was seen: others drop the proof, the old ones bring it back", () => {
    const bare = { ...step, command: null }, other = stepWith(bare, { text: "Something else" }, bare);
    expect(other.call).toBeNull();
    expect(stepWith(other, { text: bare.text }, bare).call).toEqual(step.call);
    expect(stepWith(step, { command: "" }, step).call).toBeNull();
  });
  it("is another one than was read when its revision, version or text moved", () => {
    const read = learnedSample.result as unknown as LearnedShow;
    expect(isMoved(read, structuredClone(read))).toBe(false);
    expect(isMoved(read, { ...read, item: { ...read.item, revision: read.item.revision + 1 } })).toBe(true);
    expect(isMoved(read, { ...read, version: { ...read.version, hash: "0" } })).toBe(true);
  });
  it("as many as were asked for may not be all", () => expect([isCut([{ items: Array(49) }]), isCut([{ items: [] }, { items: Array(50) }])]).toEqual([false, true]));
  it("goes out without empty lines and steps", () => {
    const out = learnedOut({ ...item, signs: [" a ", ""], steps: [...item.steps, { text: " ", command: null, call: null }], script: " " });
    expect([out.signs, out.steps.length, out.script]).toEqual([["a"], 1, null]);
  });
});
