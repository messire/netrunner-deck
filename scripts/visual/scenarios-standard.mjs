/**
 * The scenarios of scenarios.mjs for the Standard lexicon (#21), for looking at, not for comparing
 * with the Netrunner baselines:
 *
 *   node scripts/visual/capture.mjs --scenarios scripts/visual/scenarios-standard.mjs \
 *     --appearance '{"lexicon":"standard"}' --url http://localhost:PORT --out DIR --dpr 1,1.25
 *
 * scenarios.mjs finds elements by their Netrunner text (`:has-text("RUNS")`). This file is not a
 * second copy of it: it imports those scenarios and puts every quoted text of a selector into
 * Standard's words, taken from the lexicon itself (`src/lexicon`, loaded through Vite), so a new
 * scenario or a renamed term needs no change here. Unlike the other scripts it reads src/ (the
 * lexicon only). A selector text that still holds a Netrunner-only word after the translation
 * stops it with an error, so a scenario is never silently captured on the wrong element.
 *
 * Names keep the Netrunner scenario names (the same state, other words).
 */
import { fileURLToPath } from "node:url";
import { createServer } from "vite";
import { scenarios as netrunner, FIXED_TIME } from "./scenarios.mjs";

export { FIXED_TIME };

const root = fileURLToPath(new URL("../..", import.meta.url));
// Only to load the lexicon's TypeScript; no port is opened.
const vite = await createServer({ root, logLevel: "silent", appType: "custom", server: { middlewareMode: true, hmr: false, watch: null } });
let lex, copy;
try {
  lex = await vite.ssrLoadModule("/src/lexicon/index.ts");
  copy = await vite.ssrLoadModule("/src/lexicon/copy.ts");
} finally {
  await vite.close();
}

/** Every Netrunner text with the Standard text at the same place, the shortest paths first. */
const pairs = new Map();
const walk = (n, s) => {
  if (typeof n === "string") { if (n && n !== s && typeof s === "string" && !pairs.has(n)) pairs.set(n, s); return; }
  if (n && typeof n === "object") for (const k of Object.keys(n)) walk(n[k], s?.[k]);
};
const [N, S] = [lex.lexiconFor("netrunner"), lex.lexiconFor("standard")];
// Names first (a section's own name wins over an entity of the same spelling), then words, then sentences.
for (const key of ["sections", "flavor", "verbs", "states", "actions", "entities", "messages", "empty", "linkStates", "phrases"]) walk(N[key], S[key]);
walk(copy.wordingFor("netrunner"), copy.wordingFor("standard"));

/** Netrunner words that Standard never shows: a selector still holding one was not translated. */
const ONLY_NETRUNNER = new Set([...pairs.keys()].flatMap((t) => t.split(/[^A-Z]+/)).filter((w) => w.length > 2 && !JSON.stringify(S).includes(w) && !JSON.stringify(copy.wordingFor("standard")).includes(w)));

/** Quoted text in a Playwright selector: `has-text("…")`, `text-is("…")`, `text="…"`, `text('…')`. */
const QUOTED = /((?:has-text|text-is|text)\(\s*|text=)(["'])(.*?)\2/g;

/** Pure. One selector in Standard's words. */
export function translate(selector) {
  if (typeof selector !== "string") return selector;
  const out = selector.replace(QUOTED, (all, head, q, text) => `${head}${q}${pairs.get(text) ?? text}${q}`);
  for (const [, , , text] of out.matchAll(QUOTED)) {
    const left = text.split(/[^A-Z]+/).filter((w) => ONLY_NETRUNNER.has(w));
    if (left.length) throw new Error(`scenarios-standard: "${text}" in ${selector} keeps Netrunner's ${left.join(", ")}`);
  }
  return out;
}

const SELECTOR_KEYS = ["click", "dblclick", "rightClick", "hover", "focus", "fill", "scrollIntoView", "scroll", "waitFor"];
const step = (s) => Object.fromEntries(Object.entries(s).map(([k, v]) => [k, SELECTOR_KEYS.includes(k) ? translate(v) : v]));

export const scenarios = netrunner.map((sc) => ({
  ...sc,
  ...(sc.steps ? { steps: sc.steps.map(step) } : {}),
  ...(sc.expect ? { expect: Array.isArray(sc.expect) ? sc.expect.map(translate) : translate(sc.expect) } : {}),
}));
