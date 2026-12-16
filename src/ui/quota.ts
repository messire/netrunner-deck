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

/** When the lit count moves from `a` to `b` segments, the delay before segment `k` switches:
 *  only the segments between the two counts switch, one after another (filling left to
 *  right, emptying right to left), the whole move in `ms`. Each switches at once at its turn. */
export function fillDelay(k: number, a: number, b: number, ms = 150): number {
  if (a === b || k < Math.min(a, b) || k >= Math.max(a, b)) return 0;
  const step = ms / Math.abs(b - a);
  return b > a ? (k - a) * step : (a - 1 - k) * step;
}

/** Which segments are lit `t` ms into a move from `a` to `b` lit (the CSS does this with
 *  transition-delay and step-start): a whole segment is on or off, never between. */
export function litAt(t: number, count: number, a: number, b: number, ms = 150): boolean[] {
  return Array.from({ length: count }, (_, k) => {
    const before = k < a, after = k < b;
    return before === after ? after : t >= fillDelay(k, a, b, ms) ? after : before;
  });
}

/** How hard a glitch frame hits: ranges for channel offset (px) and opacity, number of torn
 *  runs, tear offset (in whole segments), number of blocks. */
export interface GlitchLevel { ch: [number, number]; chOp: [number, number]; tears: [number, number]; tear: [number, number]; blocks: [number, number] }
export const GLITCH_YELLOW: GlitchLevel = { ch: [1, 3], chOp: [0.4, 0.7], tears: [1, 3], tear: [1, 1], blocks: [0, 2] };
export const GLITCH_RED: GlitchLevel = { ch: [2, 5], chOp: [0.6, 0.95], tears: [3, 6], tear: [1, 2], blocks: [2, 5] };

/** One glitch layer in one frame: hidden, or the whole segments [a, z) shifted by `shift`
 *  whole segments, in colour `gc` (unchanged when absent). */
export type GlitchLayer = null | { a: number; z: number; shift: number; opacity: number; gc?: string };
/** Layers 0, 1: red and cyan channels; 2–7: tears; 8–12: blocks. */
export const GLITCH_LAYERS = 13;

/**
 * A glitch frame over `n` lit segments: a damaged digital signal. Red/cyan channel copies
 * slip sideways on their own, runs of lit segments are torn out of place, short contrasting
 * blocks flash. Every layer shows whole segments and moves by whole segments, so no frame
 * shows a part of one. `amp` scales the channel offsets (the compact bar's is half).
 */
export function glitchFrame(n: number, g: GlitchLevel, amp: number, random: () => number = Math.random): GlitchLayer[] {
  const rand = (lo: number, hi: number) => lo + random() * (hi - lo);
  const int = (lo: number, hi: number) => Math.floor(rand(lo, hi + 1 - 1e-9));
  const pickOf = <T,>(xs: T[]) => xs[Math.floor(random() * xs.length)];
  const side = () => (random() < 0.5 ? -1 : 1);
  const out: GlitchLayer[] = [];
  // channels: the lit run, shifted by whole segments
  for (const sign of [-1, 1]) {
    if (n < 1 || random() < 0.15) { out.push(null); continue; }
    const shift = sign * Math.max(1, Math.round((amp * rand(g.ch[0], g.ch[1])) / 2));
    out.push({ a: 0, z: n, shift, opacity: rand(g.chOp[0], g.chOp[1]) });
  }
  // tears: runs of lit segments moved sideways by whole segments
  const active = Math.round(rand(g.tears[0], g.tears[1]));
  for (let j = 0; j < 6; j++) {
    if (j >= active || n < 1) { out.push(null); continue; }
    const a = int(0, Math.floor(n / 2)), z = int(Math.max(a + 1, Math.ceil(n / 2)), n);
    const gc = random() < 0.75 ? "var(--q)" : pickOf(["var(--fx-channel-a)", "var(--fx-channel-b)", "var(--fx-flash)"]);
    const shift = side() * int(g.tear[0], g.tear[1]);
    out.push({ a, z, shift, opacity: rand(0.75, 1), gc });
  }
  // block artifacts: one to three whole segments of the lit run, in place
  const nb = Math.round(rand(g.blocks[0], g.blocks[1]));
  for (let j = 0; j < 5; j++) {
    if (j >= nb || n < 1) { out.push(null); continue; }
    const a = int(0, n - 1);
    const gc = pickOf(["var(--fx-flash)", "var(--q)", "var(--fx-channel-b)", "var(--fx-channel-a)", "var(--fx-void)"]);
    out.push({ a, z: Math.min(n, a + int(1, 3)), shift: 0, opacity: rand(0.6, 1), gc });
  }
  return out;
}
