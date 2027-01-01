/** Classic's working glyph (#40), a small SVG as a `data:` URL. */

const svg = (body: string, view = 24) =>
  `<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 ${view} ${view}'>${body}</svg>`;
/** `url("data:…")`: single quotes inside, `#` `<` `>` escaped, so the value never leaves its declaration. */
export const dataUrl = (s: string) => `url("data:image/svg+xml,${s.replace(/</g, "%3C").replace(/>/g, "%3E")}")`;

/** The working glyph in a variant's colours: a still ring with a stronger arc (Classic does not animate it). */
export const workingGlyph = (track: string, arc: string) => dataUrl(svg(
  `<circle cx='14' cy='14' r='9' fill='none' stroke='${track.replace("#", "%23")}' stroke-width='3'/>` +
  `<path d='M14 5a9 9 0 0 1 9 9' fill='none' stroke='${arc.replace("#", "%23")}' stroke-width='3' stroke-linecap='round'/>`, 28));
