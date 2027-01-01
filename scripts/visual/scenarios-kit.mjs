/**
 * The shared controls in every state (#233): the page `?kit` of the development build (src/kit).
 *
 *   node scripts/visual/capture.mjs --scenarios scripts/visual/scenarios-kit.mjs --url http://localhost:PORT --out DIR --dpr 1,1.25 --png \
 *     --appearance '{"theme":"zen","mode":"light"}'
 */
export const FIXED_TIME = Date.UTC(2026, 11, 27, 12, 0, 0);
export const scenarios = [
  { name: "kit", query: "?kit", storage: {}, steps: [], expect: ".kit", size: { width: 1440, height: 1100 } },
  { name: "kit-narrow", query: "?kit", storage: {}, steps: [], expect: ".kit", size: { width: 1100, height: 1100 } },
  { name: "kit-icons", query: "?kit=icons", storage: {}, steps: [], expect: ".kit-icons" },
  { name: "kit-dialog", query: "?kit=dialog", storage: {}, steps: [], expect: ".dlgbox" },
];
