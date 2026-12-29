import { For } from "solid-js";
import { litSegments } from "./quota";

/** 5 % each, so half is ten. */
const SEGMENTS = 20;

/**
 * A share of a whole in whole segments, with its figure. QuotaBar's segments and
 * its rule for lighting them, without its colours and effects: a share warns of
 * nothing.
 */
export function ShareBar(p: { /** 0..100; null: not known. */ pct: number | null; text: string }) {
  const lit = () => litSegments(p.pct, SEGMENTS) ?? 0;
  return (
    <span class="share-bar">
      <span class="sb-segs" aria-hidden="true"><For each={Array.from({ length: SEGMENTS }, (_, k) => k)}>{(k) => <i class={k < lit() ? "on" : ""} />}</For></span>
      <span class="sb-pc">{p.text}</span>
    </span>
  );
}
