import { describe, expect, it } from "vitest";
import { nextAccount, ordered } from "./accountPrefs";

const acc = (number: number, email: string, active: boolean, five: number, week = 0) =>
  ({ number, email, active, usage: { fiveHour: { pct: five }, sevenDay: { pct: week } } });

describe("auto-switch", () => {
  const on = { on: true, order: [] as string[], off: [] as string[] };
  it("stays while the active account has room", () => {
    expect(nextAccount([acc(1, "a@x", true, 80), acc(2, "b@x", false, 0)], on)).toBeNull();
  });
  it("moves to the next account with room when the active one is at its limit", () => {
    expect(nextAccount([acc(1, "a@x", true, 100), acc(2, "b@x", false, 100), acc(3, "c@x", false, 10)], on)).toBe(3);
    expect(nextAccount([acc(1, "a@x", true, 10, 100), acc(2, "b@x", false, 0)], on)).toBe(2);
  });
  it("follows the user's order and skips accounts taken out", () => {
    const list = [acc(1, "a@x", true, 100), acc(2, "b@x", false, 0), acc(3, "c@x", false, 0)];
    expect(nextAccount(list, { on: true, order: ["c@x", "b@x"], off: [] })).toBe(3);
    expect(nextAccount(list, { on: true, order: ["c@x", "b@x"], off: ["c@x"] })).toBe(2);
    expect(nextAccount(list, { on: false, order: [], off: [] })).toBeNull();
  });
  it("sorts unknown accounts after the ordered ones", () => {
    expect(ordered([{ email: "a@x" }, { email: "b@x" }, { email: "c@x" }], ["c@x"]).map((a) => a.email)).toEqual(["c@x", "a@x", "b@x"]);
  });
});
