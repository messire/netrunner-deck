import { expect, it } from "vitest";
import sample from "../server/fixtures/orch/deck.learn.curator.get.json";
import type { Curator } from "./catalog";
import { dayLimit, seenText, trialOf, trialsOf, type Trial } from "./curatorRules";

const c = sample.result as unknown as Curator, t = c.trials[0];
it("tells the effect for each task, and says what nobody counted (#142)", () => {
  expect(seenText(t.seen_old)).toBe("4 of 5 done · 1.8 rounds a gig · 82K tokens a gig");
  expect(seenText(t.seen_new)).toBe("3 of 3 done · 1.3 rounds a gig · tokens not known");
  expect(seenText({ tasks: 0, done: 0, rounds: 0, tokens: null })).toBe("not used yet");
});
it("finds the change that brought a version, the newest one", () => {
  const all: Curator = { ...c, trials: [{ ...t, outcome: "taken", since_ms: 5 }, { ...t, since_ms: 1 }, { ...t, outcome: "rejected", since_ms: 9 }] };
  expect(trialsOf(all).map((x: Trial) => x.outcome)).toEqual(["running", "rejected", "taken"]);
  expect([trialOf(all, "reviewer", 2)?.since_ms, trialOf(all, "reviewer", 1), trialOf(undefined, "reviewer", 2)]).toEqual([9, undefined, undefined]);
});
it("a limit a day is a whole number, 0 too", () => expect([dayLimit("0"), dayLimit(" 5 "), dayLimit(""), dayLimit("1.5"), dayLimit("-1")]).toEqual([0, 5, null, null, null]));
