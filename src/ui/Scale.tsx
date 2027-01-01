import { Index, createMemo, createSignal, onCleanup, onMount } from "solid-js";
import { tokenValue } from "../theme/engine";
import { litSegments, segmentCount, type QuotaTokens } from "./quota";

// One observer for every scale on screen: a table of them is measured in one go, before it is painted.
const widths = new WeakMap<Element, (w: number) => void>();
let observer: ResizeObserver | undefined;
const watch = (el: Element, fn: (w: number) => void) => {
  widths.set(el, fn);
  observer ??= new ResizeObserver((es) => { for (const e of es) if (e.contentRect.width > 0) widths.get(e.target)?.(e.contentRect.width); });
  observer.observe(el);
  return () => observer!.unobserve(el);
};
const px = (name: "quota-segment" | "quota-gap" | "quota-segment-min") => parseFloat(tokenValue(name));
const tokens = (): QuotaTokens => ({ seg: px("quota-segment"), gap: px("quota-gap"), segMin: px("quota-segment-min") });

/**
 * How much of a whole, in whole segments: as many as its width holds, lit by the rule of
 * `litSegments`. `pct` null is no figure, drawn as a thin broken line, not as 0 %. Decoration: the
 * exact figure stands beside it. The gauge of a usage window, with its tiers and effects, is
 * QuotaBar, of the same segments. Only a segment that turns is written (`classList`): many scales stand on a screen that polls.
 */
export function Scale(p: { /** 0..100; null: not known. */ pct: number | null; size?: "normal" | "compact" }) {
  let el!: HTMLSpanElement;
  const [width, setWidth] = createSignal(0);
  onMount(() => onCleanup(watch(el, setWidth)));
  const slots = createMemo(() => Array.from({ length: segmentCount(width(), tokens()) }, (_, k) => k));
  const lit = createMemo(() => litSegments(p.pct, slots().length));
  return (
    <span ref={el} class="ui-scale" classList={{ "is-none": lit() === null, "is-compact": p.size === "compact" }} aria-hidden="true">
      <Index each={slots()}>{(k) => <i classList={{ on: k() < (lit() ?? 0) }} />}</Index>
    </span>
  );
}
