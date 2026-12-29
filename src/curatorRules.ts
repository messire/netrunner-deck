/** What the screens make of the curator's trials (#142). Pure. */
import type { Curator, Observed } from "./catalog";
import { wording } from "./lexicon/copy";
import { shortCount } from "./orch";

export type Trial = Curator["trials"][number];
/** Those still running first, then the newest. */
export const trialsOf = (c: Curator): Trial[] => [...c.trials].sort((a, b) => Number(b.outcome === "running") - Number(a.outcome === "running") || b.since_ms - a.since_ms);
/** The newest trial of a version of a role: the change that brought it. */
export const trialOf = (c: Curator | undefined, role: string, version: number) => c?.trials.filter((t) => t.role === role && t.new === version).sort((a, b) => b.since_ms - a.since_ms)[0];
/** What was seen with a version. Rounds and tokens are for each task: the two versions had not the same number of them. */
export function seenText(o: Observed): string {
  const w = wording.curator;
  if (!o.tasks) return w.seenNone;
  return [w.seenDone(o.done, o.tasks), w.seenRounds(+(o.rounds / o.tasks).toFixed(1)), o.tokens === null ? w.tokensUnknown : w.seenTokens(shortCount(Math.round(o.tokens / o.tasks)))].join(" · ");
}
/** A limit a day as typed: a whole number, 0 is none. */
export const dayLimit = (s: string): number | null => (/^\d+$/.test(s.trim()) && Number.isSafeInteger(+s) ? +s : null);
