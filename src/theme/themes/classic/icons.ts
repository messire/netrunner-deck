/**
 * Classic's pictures (#40): plain outline IDE icons and chevrons, drawn here as small SVGs and
 * used as `data:` URLs. Every one is an alpha mask (the CSS paints it in the element's own colour,
 * `seal-ink`, `currentColor` or the state colour), so one file serves both modes. 24×24, 1.75px
 * strokes, round caps: the usual line icons of an editor, not a picture of any product.
 */

const svg = (body: string, view = 24) =>
  `<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 ${view} ${view}'>${body}</svg>`;
/** Lines in black (a mask reads the alpha only). */
const lines = (d: string, width = 1.75) =>
  svg(`<g fill='none' stroke='%23000' stroke-width='${width}' stroke-linecap='round' stroke-linejoin='round'>${d}</g>`);
const solid = (d: string, view = 24) => svg(`<g fill='%23000'>${d}</g>`, view);

/** `url("data:…")`: single quotes inside, `#` `<` `>` escaped, so the value never leaves its declaration. */
export const dataUrl = (s: string) => `url("data:image/svg+xml,${s.replace(/</g, "%3C").replace(/>/g, "%3E")}")`;

export const ICONS = {
  /** DECK: a terminal window with a prompt. */
  deck: lines("<rect x='3' y='4.5' width='18' height='15' rx='2'/><path d='M7 9.5l3 2.5-3 2.5M12.5 15H17'/>"),
  /** HARNESS: three sliders. */
  loadout: lines("<path d='M4 7h9M17 7h3M4 12h3M11 12h9M4 17h11M19 17h1'/><circle cx='15' cy='7' r='2'/><circle cx='9' cy='12' r='2'/><circle cx='17' cy='17' r='2'/>"),
  /** PULL LOG: an arrow down into a tray. */
  uplink: lines("<path d='M12 4v10M8 10l4 4 4-4M4 15v3a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-3'/>"),
  /** ARCHIVE: a box with a lid. */
  archive: lines("<rect x='3' y='4' width='18' height='5' rx='1'/><path d='M5 9v9a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V9M10 13h4'/>"),
  /** STATISTICS: three columns on a line. */
  telemetry: lines("<path d='M4 20h16M7 16v-4M12 16V5M17 16V9'/>"),
  /** A fold chevron pointing right (the CSS turns it down when open). */
  chevron: lines("<path d='M9 5l7 7-7 7'/>", 2.5),
  /** The tree's "active only" mode: a funnel. */
  filter: lines("<path d='M4 5h16l-6 7.5V19l-4-2v-4.5z'/>", 2.25),
  /** Session states (Session Map, its legend, the tree): one shape each, so a state reads without its colour. */
  "state-working": solid("<circle cx='6' cy='6' r='5.5'/>", 12),
  "state-blocked": solid("<path d='M6 .5L11.7 11H.3z'/>", 12),
  "state-recent": solid("<path d='M6 .3L11.7 6 6 11.7.3 6z'/>", 12),
  "state-idle": svg("<circle cx='6' cy='6' r='4.4' fill='none' stroke='%23000' stroke-width='2.2'/>", 12),
  "state-shell": svg("<rect x='1.1' y='1.1' width='9.8' height='9.8' rx='1.5' fill='none' stroke='%23000' stroke-width='2.2'/>", 12),
} as const;

/** The working glyph in a variant's colours: a still ring with a stronger arc (Classic does not animate it). */
export const workingGlyph = (track: string, arc: string) => dataUrl(svg(
  `<circle cx='14' cy='14' r='9' fill='none' stroke='${track.replace("#", "%23")}' stroke-width='3'/>` +
  `<path d='M14 5a9 9 0 0 1 9 9' fill='none' stroke='${arc.replace("#", "%23")}' stroke-width='3' stroke-linecap='round'/>`, 28));

export type IconName = keyof typeof ICONS;
export const icon = (n: IconName) => dataUrl(ICONS[n]);
