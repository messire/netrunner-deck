/** QuotaBar geometry and fill: pure numbers, shared by both modes. The sizes come from the
 *  `--ui-quota-*` tokens in ui.css (read off the bar), never from constants here. */
export interface QuotaTokens {
  /** Target segment width, px. */
  seg: number;
  /** Space between segments, px. */
  gap: number;
  /** A bar narrower than one segment still holds one from this width, px. */
  segMin: number;
}

const px = (s: string, name: string) => {
  const v = parseFloat(s);
  if (!Number.isFinite(v)) throw new Error(`QuotaBar: token ${name} is missing`);
  return v;
};

/** The tokens as the element sees them (a mode may override them). */
export function readTokens(style: { getPropertyValue(name: string): string }): QuotaTokens {
  const get = (name: string) => px(style.getPropertyValue(name), name);
  return { seg: get("--ui-quota-seg"), gap: get("--ui-quota-gap"), segMin: get("--ui-quota-seg-min") };
}

/** Segments that fit: floor((width + gap) / (seg + gap)); the remainder is shared by them. */
export function segmentCount(width: number, t: QuotaTokens): number {
  if (!(width > 0)) return 0;
  const n = Math.floor((width + t.gap) / (t.seg + t.gap));
  return n > 0 ? n : width >= t.segMin ? 1 : 0;
}

/** The width each segment gets once the remainder is shared. */
export function segmentWidth(width: number, count: number, gap: number): number {
  return count > 0 ? Math.max(0, (width - (count - 1) * gap) / count) : 0;
}

/** Whole segments lit for a figure: the nearest whole number of `count`. A segment is
 *  never lit in part. 0 % lights none and 100 % all; any other figure lights at least
 *  one and leaves at least one dark, so 1 % never reads as 0 % nor 99 % as 100 %.
 *  null stays null: no figure is not 0 %. */
export function litSegments(pct: number | null, count: number): number | null {
  if (pct == null || !Number.isFinite(pct)) return null;
  if (count <= 0 || pct <= 0) return 0;
  if (pct >= 100) return count;
  if (count === 1) return pct >= 50 ? 1 : 0;
  return Math.min(count - 1, Math.max(1, Math.round((pct / 100) * count)));
}

/** The lit segments as a share of the bar's width (0..1), from the bar's start to the end of
 *  the last lit segment: what glow and scan cover. Always a segment edge. */
export function litShare(lit: number | null, width: number, count: number, gap: number): number {
  if (lit == null || lit <= 0 || width <= 0 || count <= 0) return 0;
  if (lit >= count) return 1;
  const s = segmentWidth(width, count, gap);
  return Math.min(1, Math.max(0, (lit * (s + gap) - gap) / width));
}
