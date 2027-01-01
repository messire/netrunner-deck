/**
 * The interface's pictograms (#234): what an icon means is its key, how it is drawn is the theme's.
 * One set of outlines on a 16 grid, drawn here; a family gives its pen (`iconSet`): a weight, ends
 * and corners, a brush, or drawings of its own for some keys (`ThemeFamily.icons`), as it gives its
 * QUICKHACKS pictures. So a theme switch changes the hand, never the meaning.
 *
 * - `nav.*` outlines: where one goes; `action.*` silhouettes: what a press does;
 *   `state.*` plain shapes: what is known of a run, a bot, a task, a link;
 *   `bot.*` outlines: what sets a bot to work.
 * - Lines stand on half pixels and silhouettes on whole ones, so 16 px is crisp; 20 and 24 scale it.
 * - Only `M L H V C Z`, absolute: a family's brush reads the outline (src/theme/themes/zen/ink.ts).
 */
export interface Drawing {
  /** Stroked with the family's pen. */
  line?: string;
  /** Filled (even-odd: a shape in a shape is a hole). */
  fill?: string;
  /** Lines already drawn as strokes with a body, that may lie over each other (non-zero). */
  ink?: string;
  /** A one-colour picture file instead, in the theme's seal ink. */
  mask?: string;
}

const r2 = (n: number) => String(Math.round(n * 100) / 100);
const at = (x: number, y: number) => `${r2(x)} ${r2(y)}`;
/** An arc as curves, degrees clockwise from the right. */
function arc(cx: number, cy: number, r: number, from: number, to: number): string {
  const n = Math.ceil(Math.abs(to - from) / 90), step = ((to - from) / n) * (Math.PI / 180), k = (4 / 3) * Math.tan(step / 4) * r;
  let a = (from * Math.PI) / 180, d = `M${at(cx + r * Math.cos(a), cy + r * Math.sin(a))}`;
  for (let i = 0; i < n; i++, a += step) {
    const b = a + step;
    d += `C${at(cx + r * Math.cos(a) - k * Math.sin(a), cy + r * Math.sin(a) + k * Math.cos(a))} ${at(cx + r * Math.cos(b) + k * Math.sin(b), cy + r * Math.sin(b) - k * Math.cos(b))} ${at(cx + r * Math.cos(b), cy + r * Math.sin(b))}`;
  }
  return d;
}
const ring = (cx: number, cy: number, r: number) => `${arc(cx, cy, r, 0, 360)}Z`;
/** A wheel of `n` teeth. */
function gear(cx: number, cy: number, out: number, inner: number, n: number): string {
  const p = (r: number, deg: number) => at(cx + r * Math.cos((deg * Math.PI) / 180), cy + r * Math.sin((deg * Math.PI) / 180));
  const step = 360 / n;
  return `M${Array.from({ length: n }, (_, i) => { const a = i * step; return [p(inner, a - step * 0.3), p(out, a - step * 0.19), p(out, a + step * 0.19), p(inner, a + step * 0.3)].join("L"); }).join("L")}Z`;
}

/** Two links of a chain, open to each other. */
const LINKS = "M6 4.5H4.5C2.5 4.5 1.5 6 1.5 8C1.5 10 2.5 11.5 4.5 11.5H6M10 4.5H11.5C13.5 4.5 14.5 6 14.5 8C14.5 10 13.5 11.5 11.5 11.5H10";
const RIBBON = "M3.5 1.5H12.5V14.5L8 11L3.5 14.5Z";
const TICK = "M2 8.5L3.75 6.75L6.5 9.5L12.25 3.75L14 5.5L6.5 13Z";
const PLAY = "M4 2L14 8L4 14Z";

/** The family's common drawings; every key has one. */
export const OUTLINES = {
  "nav.deck": { line: "M1.5 2.5H14.5V13.5H1.5ZM4.5 5.5L7 8L4.5 10.5M8.5 10.5H11.5" },
  "nav.loadout": { line: "M1.5 4.5H7.5M12 4.5H14.5M1.5 11.5H4M8.5 11.5H14.5M7.5 2.5H11.5V6.5H7.5ZM4.5 9.5H8.5V13.5H4.5Z" },
  "nav.uplink": { line: "M7.5 1.5V9.5M4 6L7.5 9.5L11 6M1.5 10.5V13.5H13.5V10.5" },
  "nav.archive": { line: "M1.5 2.5H14.5V5.5H1.5ZM2.5 5.5V13.5H13.5V5.5M6 8.5H10" },
  "nav.telemetry": { line: "M1.5 14.5H14.5M2.5 12.5V8.5H4.5V12.5ZM6.5 12.5V1.5H8.5V12.5ZM10.5 12.5V5.5H12.5V12.5Z" },
  "nav.settings": { line: `${gear(8, 8, 6.9, 5, 8)}${ring(8, 8, 2)}` },
  "nav.quickhacks": { line: "M9.5 1.5L3 9H7.5L6.5 14.5L13 6.5H8.5Z" },
  "nav.constructs": { line: "M8 1.5L13.5 4.5V11.5L8 14.5L2.5 11.5V4.5ZM2.5 4.5L8 7.5L13.5 4.5M8 7.5V14.5" },
  "nav.tasks": { line: "M1.5 2.5L3 4L5.5 1.5M8 2.5H14.5M1.5 7.5L3 9L5.5 6.5M8 7.5H14.5M1.5 12.5L3 14L5.5 11.5M8 12.5H14.5" },
  "nav.daemons": { line: "M5.5 1.5H9.5V5.5H5.5ZM1.5 10.5H5.5V14.5H1.5ZM9.5 10.5H13.5V14.5H9.5ZM7.5 5.5V8M3.5 10.5V8H11.5V10.5" },
  "nav.bookmark": { line: RIBBON },
  // What TELEMETRY groups by: a server's units, a person, a plug, a chip, one to many, a way in.
  "nav.nodes": { line: "M1.5 2.5H14.5V6.5H1.5ZM1.5 9.5H14.5V13.5H1.5ZM4 4.5H5.5M4 11.5H5.5" },
  "nav.identities": { line: `${ring(8, 5, 3)}M2.5 14.5V13C2.5 11 4 9.5 6 9.5H10C12 9.5 13.5 11 13.5 13V14.5` },
  "nav.providers": { line: "M5.5 1.5V5.5M10.5 1.5V5.5M3.5 5.5H12.5V8L10 10.5H6L3.5 8ZM8 10.5V14.5" },
  "nav.models": { line: "M4.5 4.5H11.5V11.5H4.5ZM6.5 4.5V1.5M9.5 4.5V1.5M6.5 11.5V14.5M9.5 11.5V14.5M4.5 6.5H1.5M4.5 9.5H1.5M11.5 6.5H14.5M11.5 9.5H14.5" },
  "nav.consumers": { line: "M1.5 6.5H4.5V9.5H1.5ZM4.5 8H11.5M7.5 8V3H11.5M7.5 8V13H11.5M11.5 1.5H14.5V4.5H11.5ZM11.5 6.5H14.5V9.5H11.5ZM11.5 11.5H14.5V14.5H11.5Z" },
  "nav.sources": { line: "M7.5 2.5H14.5V13.5H7.5M1.5 8H10.5M7.5 5L10.5 8L7.5 11" },
  "nav.search": { line: `${ring(6.5, 6.5, 5)}M10.5 10.5L14.5 14.5` },
  "nav.folder": { line: "M1.5 3.5H6L7.5 5.5H14.5V13.5H1.5Z" },
  "nav.branch": { line: `${ring(4.5, 3.5, 2)}${ring(4.5, 12.5, 2)}${ring(11.5, 5.5, 2)}M4.5 5.5V10.5M11.5 7.5C11.5 9.5 8 9 4.5 10.5` },
  "nav.file": { line: "M3.5 1.5H9.5L12.5 4.5V14.5H3.5ZM6 8.5H10M6 11.5H10" },
  "nav.fold": { line: "M5.5 3.5L10 8L5.5 12.5" },
  "nav.filter": { line: "M1.5 2.5H14.5L9.5 8.5V13.5L6.5 11.5V8.5Z" },

  // What sets a bot to work: a period, a calendar, a line it listens to, an event; a chat that wakes itself.
  "bot.interval": { line: `${ring(8, 8, 6.5)}M7.5 4V8.5H11` },
  "bot.cron": { line: "M1.5 3.5H14.5V14.5H1.5ZM1.5 6.5H14.5M4.5 1V3.5M11.5 1V3.5M4 9.5H6M9.5 9.5H11.5M4 12H6" },
  "bot.live": { line: [[3.5, 45], [6.5, 45]].map(([r, a]) => arc(8, 8, r, -a, a) + arc(8, 8, r, 180 - a, 180 + a)).join(""), fill: ring(8, 8, 1.5) },
  "bot.event": { line: "M3.5 11.5V7C3.5 4 5.5 2 8 2C10.5 2 12.5 4 12.5 7V11.5M1.5 11.5H14.5M6.5 14.5H9.5" },
  "bot.chat": { line: "M1.5 2.5H14.5V11.5H8L4.5 14.5V11.5H1.5ZM4.5 5.5H11.5M4.5 8.5H9" },

  "action.close": { line: "M3.5 3.5L12.5 12.5M12.5 3.5L3.5 12.5" },
  "action.remove": { fill: "M6 1H10V2H14V4H2V2H6ZM3 5H13L12 15H4ZM6 7H7V13H6ZM9 7H10V13H9Z" },
  "action.add": { fill: "M7 2H9V7H14V9H9V14H7V9H2V7H7Z" },
  "action.less": { fill: "M2 7H14V9H2Z" },
  "action.refresh": { line: arc(8, 8, 5.5, -50, -345), fill: "M14 1V7H8Z" },
  "action.play": { fill: PLAY },
  "action.edit": { fill: "M11.5 1L15 4.5L13 6.5L9.5 3ZM8.5 4L12 7.5L5 14.5H1.5V11Z" },
  "action.reply": { fill: "M7 2V6H9C12.5 6 14.5 8.5 14.5 13.5C13 10.5 11.5 10 9 10H7V14L1 8Z" },
  "action.copy": { fill: "M6 5H14V15H6ZM2 1H11V4H9V3H4V10H5V12H2Z" },
  "action.maximize": { line: "M2.5 2.5H13.5V13.5H2.5Z" },
  "action.pin": { fill: "M4 1H12V2.5L11 3.5V7L13 9V10H9V14L8 15.5L7 14V10H3V9L5 7V3.5L4 2.5Z" },
  "action.hide": { line: "M3.5 3.5L8 8L3.5 12.5M8.5 3.5L13 8L8.5 12.5" },
  "action.more": { fill: "M7 2H9V4H7ZM7 7H9V9H7ZM7 12H9V14H7Z" },
  "action.up": { fill: "M8 2L13.5 7.5L12 9L9 6V14H7V6L4 9L2.5 7.5Z" },
  "action.down": { fill: "M8 14L2.5 8.5L4 7L7 10V2H9V10L12 7L13.5 8.5Z" },
  "action.left": { fill: "M2 8L7.5 2.5L9 4L6 7H14V9H6L9 12L7.5 13.5Z" },
  "action.right": { fill: "M14 8L8.5 13.5L7 12L10 9H2V7H10L7 4L8.5 2.5Z" },
  "action.swap": { fill: "M11 1L15 5L11 9V6H2V4H11ZM5 7V10H14V12H5V15L1 11Z" },
  "action.show": { line: `M1.5 8C3.5 5 5.5 3.5 8 3.5C10.5 3.5 12.5 5 14.5 8C12.5 11 10.5 12.5 8 12.5C5.5 12.5 3.5 11 1.5 8Z`, fill: ring(8, 8, 2.25) },
  "action.conceal": { line: "M1.5 8C3.5 5 5.5 3.5 8 3.5C10.5 3.5 12.5 5 14.5 8C12.5 11 10.5 12.5 8 12.5C5.5 12.5 3.5 11 1.5 8ZM3.5 14.5L12.5 1.5" },
  "action.mode": { fill: "M2 3L8 8L2 13ZM8 3L14 8L8 13Z" },
  "action.enter": { line: "M13.5 3.5V8.5H2.5M6.5 4.5L2.5 8.5L6.5 12.5" },
  "action.check": { fill: TICK },
  "action.bookmarked": { fill: "M3 1H13V15L8 11.5L3 15Z" },

  "choice.on": { fill: "M1 1H15V15H1ZM3.5 8.5L6.75 11.75L12.5 6L11 4.5L6.75 8.75L5 7Z" },
  "choice.off": { line: "M1.5 1.5H14.5V14.5H1.5Z" },

  "state.running": { fill: PLAY },
  "state.paused": { fill: "M3 2H7V14H3ZM9 2H13V14H9Z" },
  "state.input": { fill: "M8 0L16 8L8 16L0 8ZM7 4H9V9H7ZM7 10H9V12H7Z" },
  "state.failed": { fill: "M3.5 1.75L8 6.25L12.5 1.75L14.25 3.5L9.75 8L14.25 12.5L12.5 14.25L8 9.75L3.5 14.25L1.75 12.5L6.25 8L1.75 3.5Z" },
  "state.done": { fill: TICK },
  "state.idle": { line: ring(8, 8, 4.5) },
  "state.recent": { line: ring(8, 8, 5.5), fill: ring(8, 8, 2.5) },
  "state.shell": { line: "M2.5 3.5L6.5 7.5L2.5 11.5M7.5 12.5H13.5" },
  "state.queued": { fill: "M2 7H4V9H2ZM7 7H9V9H7ZM12 7H14V9H12Z" },
  "state.stopped": { fill: "M3 3H13V13H3Z" },
  "state.warning": { fill: "M8 1L16 15H0ZM7 6H9V10H7ZM7 11H9V13H7Z" },
  "state.linked": { line: LINKS, fill: "M5 7H11V9H5Z" },
  "state.lost": { line: `${LINKS}M6 13.5L10 2.5` },
  "state.unknown": { line: "M4.5 5.5C4.5 3.5 6 2.5 8 2.5C10 2.5 11.5 3.5 11.5 5.5C11.5 7.5 8 7.5 8 10", fill: "M7 12H9V14H7Z" },
} as const satisfies Record<string, Drawing>;

export type IconKey = keyof typeof OUTLINES;
export const ICON_KEYS = Object.keys(OUTLINES) as IconKey[];
/** What may be known of a run, a bot, a task, a node or its link. */
export type StateName = Extract<IconKey, `state.${string}`> extends `state.${infer N}` ? N : never;

/** A family's hand. */
export interface IconArt {
  /** The line's width on the 16 grid, its ends and corners. */
  weight: number;
  cap: "butt" | "round" | "square";
  join: "miter" | "round";
  drawings: Readonly<Record<IconKey, Drawing>>;
  /** Its own marks for the state of a run (`RunMark`), 1px lines whatever the pen; a state without one shows its `state.*` sign. */
  runs?: Readonly<Partial<Record<StateName, Drawing>>>;
}

/** A square with its lower right corner cut at 45°, and what stands in it: a run's state as a discrete indicator of a display (#257). */
const PLATE = "M2 2H14V10L10 14H2Z", CONTOUR = "M2.5 2.5H13.5V9.8L9.8 13.5H2.5Z";
export const CHAMFERED: NonNullable<IconArt["runs"]> = {
  running: { fill: PLATE },
  recent: { line: CONTOUR, fill: "M5 5H10V10H5Z" },
  idle: { line: CONTOUR },
  input: { fill: `${PLATE}M7 4H9V9H7ZM7 10H9V12H7Z` },
  failed: { line: CONTOUR, fill: "M5.5 4.25L7.5 6.25L9.5 4.25L10.75 5.5L8.75 7.5L10.75 9.5L9.5 10.75L7.5 8.75L5.5 10.75L4.25 9.5L6.25 7.5L4.25 5.5Z" },
  shell: { line: `${CONTOUR}M5 5.5L7 7.5L5 9.5M8 9.5H10` },
  unknown: { line: "M2.5 5.5V2.5H5.5M10.5 2.5H13.5V5.5M5.5 13.5H2.5V10.5M6 8H10" },
};

/** The common outlines in a family's pen; `brush` redraws each, `own` replaces some. */
export const iconSet = (pen: Omit<IconArt, "drawings">, own: Partial<Record<IconKey, Drawing>> = {}, brush: (d: Drawing) => Drawing = (d) => d): IconArt => ({
  ...pen,
  drawings: Object.fromEntries(ICON_KEYS.map((k) => [k, own[k] ?? brush(OUTLINES[k])])) as unknown as Record<IconKey, Drawing>,
});
