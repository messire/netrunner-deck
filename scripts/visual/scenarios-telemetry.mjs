/**
 * TELEMETRY (#153) in the stand-in on its demo week (`?telemetry=`, src/standin-telemetry.ts).
 * No text of a lexicon in a selector: the same file serves every theme and lexicon.
 *
 *   node scripts/visual/capture.mjs --scenarios scripts/visual/scenarios-telemetry.mjs --url http://localhost:PORT --out DIR --dpr 1 \
 *     --appearance '{"theme":"zen","mode":"light"}'
 */
/** The last day of the demo week, 21 – 27 December 2026. */
export const FIXED_TIME = Date.UTC(2026, 11, 27, 12, 0, 0);
const metric = (n) => ({ click: `.tm-pick >> nth=0 >> button >> nth=${n}` });
const group = (n) => ({ click: `.tm-pick >> nth=1 >> button >> nth=${n}` });
const open = (n) => ({ click: `.tm-open >> nth=${n}` });
/** Friday's column, by the keyboard. */
const friday = [{ focus: ".uc-col[tabindex='0']" }, ...Array.from({ length: 4 }, () => ({ press: "ArrowRight" }))];
const S = (name, kinds, steps = [], o = {}) => ({ name: `telemetry-${name}`, query: `?telemetry=${kinds}`, storage: { "deck.view": "telemetry" }, steps, ...o });
export const scenarios = [
  S("callout", "nodes", friday),
  // The window of the design, and the smallest Deck has.
  S("window", "nodes", friday, { size: { width: 1440, height: 840 } }),
  S("narrow", "nodes,many,partial", [group(3), open(0)], { size: { width: 1100, height: 700 } }),
  S("usd", "nodes", [metric(1)]),
  S("calls", "nodes", [metric(2)]),
  S("time", "nodes", [metric(3)]),
  S("detail", "nodes", [open(0), open(1), open(2), open(3), open(4)]),
  S("period", "nodes", [{ click: ".tm-range" }]),
  S("many", "nodes,many", [group(3)]),
  S("partial", "nodes,partial"),
  S("offline", "nodes,offline,old"),
  S("empty", "nodes,empty"),
  S("loading", "nodes,never"),
  S("error", "nodes,fail"),
];
