/**
 * What a node has of ADR 0018 (`deck.{providers,policy,task,role,learn,harness}.*`). A node that does not know a method,
 * or has the part switched off, answers `unknown_method`: the part is absent there, never shown as empty.
 */
import { dateOf, plain, span } from "./constructs";
import { unknownMethod } from "./ice";
import { wording } from "./lexicon/copy";
import type { Able, Limit } from "./providers";

/** `asking`: not known yet; `absent`: the node has none of it; `lost`: it did not answer, `data` is what it said last. */
export type Part<T> = { is: "asking" } | { is: "absent" } | { is: "lost"; why: string; data?: T } | { is: "here"; data: T };

/** Pure. A part after an answer that was an error. */
export const refused = <T>(had: Part<T>, e: unknown): Part<T> => (unknownMethod(String(e)) ? { is: "absent" } : { is: "lost", why: plain(e), ...("data" in had && had.data !== undefined ? { data: had.data } : {}) });
export const dataOf = <T>(p: Part<T>): T | undefined => ("data" in p ? p.data : undefined);

/** Pure. Yes, no with its reason, or not known; never a yes that nobody gave. */
export const ableText = (a: Able | undefined): string => { const w = wording.providers; return a?.is === "yes" ? w.yes : a?.is === "no" ? w.no(a.why) : w.unknown; };

/** Pure. The abilities nobody answered for: said to be unknown, or not said at all. */
export const unknownAbilities = (can: Partial<Record<string, Able>>, all: string[]): string[] => [...new Set([...all, ...Object.keys(can)])].filter((k) => can[k]?.is !== "yes" && can[k]?.is !== "no");

/** Pure. A time to come, by the clock and how long until then. `skew`: how far the node's clock is ahead. */
export const untilText = (ms: number, now: number, skew = 0): string => { const left = ms - skew - now; return left <= 0 ? dateOf(ms - skew) : wording.providers.until(dateOf(ms - skew), span(left)); };

/** Pure. Three words for a limit: what is not known is not used up. */
export function limitText(l: Limit, now: number): string {
  const w = wording.providers;
  if (l.is === "has_room") return w.hasRoom;
  if (l.is === "not_known") return w.limitUnknown;
  return l.until_ms === null ? w.usedUp : `${w.usedUp} · ${untilText(l.until_ms, now)}`;
}

/** Pure. A number of tokens in a few characters: `200K`, `2M`. */
export const shortCount = (n: number): string => (n >= 1e6 ? `${+(n / 1e6).toFixed(1)}M` : n >= 1000 ? `${Math.round(n / 1000)}K` : String(n));
