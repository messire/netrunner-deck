import { describe, expect, it } from "vitest";
import { cameTo, endOf, harnessOf, mayApply, modeOf, parseExamples, type Compared, type Comparison, type Side, type Verdict } from "./botAdvice";

const side = (o: Partial<Side> = {}): Side => ({ text: "Done.", skipped: false, double: 0, calls: 2, tokens: 1000, usd: 0.1, ms: 1000, ...o });
const line = (verdict: Verdict, judged = true): Compared => ({ key: "a", verdict, judged, missed: false, from: side(), to: side({ tokens: 400 }) });
const report = (lines: Compared[], o: Partial<Comparison> = {}): Comparison => {
  const n = (v: Verdict) => lines.filter((l) => l.verdict === v).length, sum = { calls: 1, usd: 0, ms: 0, double: 0, failed: 0 };
  return { draft: "d", version: 1, state: "done", at_ms: 0, of: lines.length, lines, same: n("same"), better: n("better"), other: n("other"), worse: n("worse"), neither: n("neither"), missed: 0, unjudged: lines.filter((l) => !l.judged).length,
    from: { ...sum, tokens: 1000 }, to: { ...sum, tokens: 400 }, may_apply: n("worse") + n("neither") === 0, ...o };
};

describe("the comparison of a bot with a draft (#229)", () => {
  it("speaks of a saving only when every example was judged and none got worse", () => {
    expect(endOf(report([line("same"), line("better")]))).toEqual({ tone: "success", text: "The draft did what is expected in all 2 examples, with 60% fewer tokens." });
    for (const c of [report([line("same"), line("worse")]), report([line("neither")]), report([line("other", false)]), report([line("same", false)]), report([], { state: "failed", reason: "the limit" })]) {
      expect(endOf(c).tone).not.toBe("success");
      expect(endOf(c).text).not.toMatch(/fewer/);
    }
  });
  it("lets nothing be applied that did worse, also when it broke off", () => {
    expect([mayApply(null), mayApply(report([line("same")])), mayApply(report([line("other", false)]))]).toEqual([true, true, true]);
    expect([mayApply(report([line("worse")])), mayApply(report([line("worse")], { state: "failed", may_apply: false })), mayApply(report([line("same")], { state: "running", may_apply: false }))]).toEqual([false, false, false]);
    expect(mayApply(report([line("same")], { state: "failed", may_apply: false }))).toBe(true);
  });
  it("says what a side came to, and what is missing", () => {
    expect(cameTo(side({ target: "acme/app", lacks: ["refund"], double: 1 }))).toBe("would write to acme/app · Done. · missing: refund · asked 1 thing twice");
    expect(cameTo(side({ skipped: true, target: "acme/app", text: "" }))).toBe("nothing to do");
    expect(cameTo(side({ error: "no answer" }))).toBe("failed: no answer");
  });
  it("takes examples only as a list of objects", () => {
    expect(parseExamples('[{"expect":["[skip]"]}]')).toEqual([{ expect: ["[skip]"] }]);
    for (const bad of ["", "{}", "[1]", "[[]]", "[null]"]) expect(typeof parseExamples(bad)).toBe("string");
  });
});

describe("with what a bot works (#226, #227)", () => {
  it("is not shown for an older server or a bot without a harness of its own", () => {
    expect([modeOf({}), harnessOf({}), harnessOf({ harness: null })]).toEqual([null, [], []]);
    expect(modeOf({ mode: { is: "ask", why: "One question." } })).toBe("One question.");
  });
  it("names what was asked for, and what is odd about what it got", () => {
    const h = { asked: { tools: ["Read"], needs: ["skill/review"] }, got: null, own: [], unverified: [], changed: [] };
    expect(harnessOf({ harness: h })).toEqual(["Read · skill/review", "not seen at a start yet"]);
    expect(harnessOf({ harness: { ...h, asked: {}, got: {}, changed: ["skill/review"], own: ["init"], unverified: ["x"] } })).toEqual(["every tool", "changed since its trial: skill/review", "Claude Code brings besides: init", "cannot be checked: x"]);
  });
});
