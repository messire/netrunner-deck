/**
 * QuotaBar's measured geometry: its width and the theme's quota tokens, and from them the
 * segment count. Re-measured when the bar's width changes (ResizeObserver) and when the
 * theme is applied (the tokens may change while the width does not). A re-measure is not a
 * new figure: it marks the bar `resizing` for a moment, so segments come and go as they
 * are, with no fill sweep; the figure and the lit state are kept.
 */
import { batch, createMemo, createSignal } from "solid-js";
import { segmentCount, type QuotaTokens } from "./quota";
import type { Clock } from "../theme/fx";

/** A width change counts as one resize until the bar has been still this long. */
export const RESIZE_QUIET_MS = 150;

const sameTokens = (a: QuotaTokens | undefined, b: QuotaTokens) => !!a && a.seg === b.seg && a.gap === b.gap && a.segMin === b.segMin;

export function createQuotaGeometry(read: () => QuotaTokens, clock: Pick<Clock, "setTimeout" | "clearTimeout">) {
  const [width, setWidth] = createSignal(0);
  const [tokens, setTokens] = createSignal<QuotaTokens>();
  const [resizing, setResizing] = createSignal(false);
  const count = createMemo(() => { const t = tokens(); return t ? segmentCount(width(), t) : 0; });
  let quiet = 0;
  /** `w`: the bar's width now. Reads the tokens again; nothing happens if neither changed. */
  const measure = (w: number) => {
    // Hidden or not laid out: keep what is there rather than drop every segment.
    if (!(w > 0)) return;
    const next = read();
    if (Math.abs(w - width()) < 0.01 && sameTokens(tokens(), next)) return;
    if (width() > 0) {
      // A width or geometry change is not a new figure: no fill sweep, no glow slide.
      setResizing(true);
      clock.clearTimeout(quiet);
      quiet = clock.setTimeout(() => setResizing(false), RESIZE_QUIET_MS);
    }
    batch(() => { if (!sameTokens(tokens(), next)) setTokens(next); setWidth(w); });
  };
  return { width, tokens, count, resizing, measure, gap: () => tokens()?.gap ?? 0, dispose: () => clock.clearTimeout(quiet) };
}
