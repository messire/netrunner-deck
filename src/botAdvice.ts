import type { ConstructDetails } from "./constructs";
import { shortCount } from "./orch";
import { span } from "./constructs";
import { wording } from "./lexicon/copy";

/**
 * What could make a bot cheaper, and what a draft of it did beside it (#229), as its node tells them (server:
 * `advise.rs`, `compare.rs`). Deck adds nothing: the user alone starts a comparison, applies a draft and goes back.
 */
export interface Advice {
  /** The same as long as what is advised is. */
  id: string;
  is: "draft" | "words" | "gaps" | "nothing";
  from: { version: number; revision: number };
  draft: Record<string, unknown> | null;
  changes: string[]; words: string[]; basis: string[]; risks: string[]; gaps: string[];
  declined: boolean; comparison: Comparison | null;
}
export interface Example { event?: unknown; /** Texts that have to come out, or `[skip]`. */ expect?: string[]; /** What each server answers, by tool. */ answers?: Record<string, Record<string, unknown>> }
export interface Side { text: string; target?: string; skipped: boolean; error?: string; lacks?: string[]; double: number; calls: number; tokens: number; usd: number; ms: number }
export type Verdict = "same" | "better" | "other" | "worse" | "neither";
export interface Compared { key: string; verdict: Verdict; judged: boolean; missed: boolean; from: Side; to: Side }
export interface Sum { calls: number; tokens: number; usd: number; ms: number; double: number; failed: number }
export interface Comparison {
  draft: string; version: number; state: "running" | "done" | "failed"; reason?: string; at_ms: number; of: number; lines: Compared[];
  same: number; better: number; other: number; worse: number; neither: number; missed: number; unjudged: number; from: Sum; to: Sum; may_apply: boolean;
}
export interface Plan { draft: string; version: number; examples: Example[]; calls: number; used: number; per_day: number; keeps: number; can: boolean; why: string[]; unjudged: number; servers: string[]; whole: boolean }

/** Pure. What the user typed as examples; a sentence when it is none. */
export function parseExamples(text: string): Example[] | string {
  const w = wording.advice;
  try {
    const v: unknown = JSON.parse(text);
    return Array.isArray(v) && v.every((e) => e !== null && typeof e === "object" && !Array.isArray(e)) ? (v as Example[]) : w.badExamples;
  } catch { return w.badExamples; }
}

/** Pure. What one side came to, in a line. */
export function cameTo(s: Side): string {
  const w = wording.advice;
  const what = s.error ? w.broke(s.error) : s.skipped ? w.skipped : s.text;
  return [s.target && !s.skipped && !s.error ? w.wouldWrite(s.target) : null, what, s.lacks?.length ? w.lacks(s.lacks.join(", ")) : null, s.double ? w.double(s.double) : null].filter(Boolean).join(" · ");
}
/** Pure. What it took: only side by side, never as a saving. */
export const took = (s: Sum): string => wording.advice.took(s.calls, shortCount(s.tokens), s.usd.toFixed(2), span(s.ms));

/** Pure. In a word, how a comparison ended. Fewer tokens with a worse result are no saving. */
export function endOf(c: Comparison): { tone: "success" | "warning" | "danger" | "neutral"; text: string } {
  const w = wording.advice;
  if (c.state === "running") return { tone: "neutral", text: w.running(c.lines.length, c.of) };
  if (c.state === "failed") return { tone: "warning", text: w.brokeOff(c.reason ?? "") };
  if (!c.may_apply) return { tone: "danger", text: w.worse(c.worse + c.neither, c.of) };
  if (c.other) return { tone: "warning", text: w.differs(c.other, c.of) };
  if (c.unjudged) return { tone: "neutral", text: w.alike(c.of, c.unjudged) };
  const less = c.from.tokens ? Math.round((1 - c.to.tokens / c.from.tokens) * 100) : 0;
  return { tone: "success", text: less > 0 ? w.saves(c.of, less) : w.savesNothing(c.of) };
}

/** Pure. May the draft be applied after that comparison? Without one it may, and is said to be not compared. */
export const mayApply = (c: Comparison | null) => !c || (c.state === "failed" ? !c.lines.some((l) => l.verdict === "worse" || l.verdict === "neither") : c.state === "done" && c.may_apply);

/** Pure. With what it works and why; an older server does not say. */
export function modeOf(d: Pick<ConstructDetails, "mode">): string | null {
  return d.mode ? [d.mode.why, d.mode.needs?.length ? wording.advice.needs(d.mode.needs.join(", ")) : null].filter(Boolean).join(" ") : null;
}
/** Pure. Its own harness in short: what was asked for, and only then what is odd about what it got. */
export function harnessOf(d: Pick<ConstructDetails, "harness">): string[] {
  const h = d.harness, w = wording.advice.harness;
  if (!h) return [];
  const asked = [h.asked.tools ? h.asked.tools.join(", ") || w.noTools : w.allTools, ...(h.asked.needs ?? []), ...(h.asked.instructions ?? [])].join(" · ");
  return [asked, h.got ? null : w.notSeen, h.changed.length ? w.changed(h.changed.join(", ")) : null, h.own.length ? w.own(h.own.join(", ")) : null, h.unverified.length ? w.unverified(h.unverified.join(", ")) : null].filter((x) => x !== null);
}
