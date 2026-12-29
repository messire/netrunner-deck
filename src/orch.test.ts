import { describe, expect, it } from "vitest";
import accounts from "../server/fixtures/orch/deck.providers.accounts.json";
import { ableText, limitText, refused, shortCount, unknownAbilities, type Part } from "./orch";
import type { ProviderAccounts } from "./providers";

const NOW = 1798560700000;

describe("a part of a node", () => {
  const here: Part<number[]> = { is: "here", data: [1] };
  it("is absent when the method is unknown, whatever was shown before", () => {
    expect(refused(here, "the server refused deck.task.list: unknown_method: unknown method deck.task.list")).toEqual({ is: "absent" });
  });
  it("keeps what it said last when it does not answer, and never makes it empty", () => {
    expect(refused(here, "no answer within 20s")).toMatchObject({ is: "lost", data: [1] });
    expect(refused({ is: "asking" }, "no answer within 20s")).not.toHaveProperty("data");
  });
});

describe("a limit in words", () => {
  const all = (accounts.result as ProviderAccounts).accounts;
  it("the samples hold all three: room, used up with its end, not known", () => {
    expect(all.map((a) => a.limit.is).sort()).toEqual(["has_room", "not_known", "used_up"]);
    for (const a of all) expect(limitText(a.limit, NOW)).toMatch(a.limit.is === "has_room" ? /^has room$/ : a.limit.is === "used_up" ? /^used up · until .+\(.+\)$/ : /not known$/);
  });
  it("used up without an end says no time", () => expect(limitText({ is: "used_up", until_ms: null } as never, NOW)).toBe("used up"));
});

it("abilities nobody answered for are named, also those left out", () => {
  expect(unknownAbilities({ steer: { is: "yes" }, images: { is: "no", why: "x" }, usage: { is: "unknown" } } as never, ["steer", "images", "resume"])).toEqual(["resume", "usage"]);
});

it("what a provider did not say is not known, not a yes", () => {
  expect(ableText(undefined)).toBe("not known");
  expect(ableText({ is: "no", why: "not in its protocol" } as never)).toBe("no: not in its protocol");
  expect([shortCount(900), shortCount(200_000), shortCount(1_500_000)]).toEqual(["900", "200K", "1.5M"]);
});
