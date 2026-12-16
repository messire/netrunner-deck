#!/usr/bin/env node
/**
 * Reads a capture directory taken under another theme (capture.mjs --appearance …) and lists what
 * still looks like Netrunner there (TH-07 #23, docs/theming-acceptance.md):
 *
 *   node scripts/visual/scan.mjs DIR [DIR…]
 *
 * Per capture, from the computed styles (elements and their pseudo-elements):
 *   - netrunner: a colour-bearing property that holds one of Netrunner Dark's palette colours
 *     (exact RGB, pure black and white aside; read from src/theme/themes/netrunner.ts); xterm rows' inline colours (the
 *     program's own output) are counted apart as `raw`;
 *   - pictures: a background-image with url();
 *   - animations: an animation-name other than none;
 *   - glow: a text-shadow other than none;
 *   - transforms: uppercase text-transform (a family without case-display shows none from CSS).
 * Prints one line per capture with findings and a summary; exits 1 if any capture has a
 * Netrunner colour, a picture or an animation. For looking at the fixture, not for Netrunner
 * captures (they are all Netrunner, of course).
 */
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const dirs = process.argv.slice(2);
if (!dirs.length) { console.error("usage: node scan.mjs DIR [DIR…]"); process.exit(2); }

const src = readFileSync(fileURLToPath(new URL("../../src/theme/themes/netrunner.ts", import.meta.url)), "utf8");
const hexes = [...src.slice(0, src.indexOf("} as const")).matchAll(/"([\w-]+)":\s*"#([0-9a-fA-F]{6})"/g)];
// Pure black and white are left out: they are the browser's defaults (an SVG's `fill`, a
// canvas's ink) and nobody's palette; the unit tests already keep them out of the fixture.
const NR = new Map(hexes.filter(([, name]) => name !== "black" && name !== "white").map(([, name, h]) => [[0, 2, 4].map((i) => parseInt(h.slice(i, i + 2), 16)).join(","), name]));

const COLOUR_PROPS = /^(?:color|background-color|background-image|border-(?:top|right|bottom|left)-color|outline-color|box-shadow|text-shadow|fill|stroke|caret-color|text-decoration-color|column-rule-color|-webkit-text-fill-color|-webkit-text-stroke-color)$/;
const rgbs = (v) => [...v.matchAll(/rgba?\((\d+), (\d+), (\d+)(?:, ([\d.]+))?\)/g)].filter((m) => m[4] === undefined || Number(m[4]) > 0).map((m) => `${m[1]},${m[2]},${m[3]}`);

function expand(file) {
  const doc = JSON.parse(readFileSync(file, "utf8"));
  const fulls = [];
  return doc.elements.map((el, i) => {
    const f = { ...(el.p >= 0 ? fulls[el.p] : {}) };
    for (const k in el.s) { if (el.s[k] === null) delete f[k]; else f[k] = el.s[k]; }
    fulls[i] = f;
    const ps = Object.entries(el.ps ?? {}).map(([n, d]) => { const m = { ...f }; for (const k in d) { if (d[k] === null) delete m[k]; else m[k] = d[k]; } return [n, m]; });
    return { k: el.k, style: f, ps, inline: el.a?.style ?? "" };
  });
}

let bad = 0;
const total = { netrunner: 0, raw: 0, pictures: 0, animations: 0, glow: 0, upper: 0 };
for (const dir of dirs) {
  const files = readdirSync(dir).filter((f) => f.endsWith(".styles.json")).sort();
  console.log(`${dir}: ${files.length} captures`);
  for (const f of files) {
    const found = { netrunner: new Set(), raw: new Set(), pictures: 0, animations: new Set(), glow: 0, upper: 0 };
    for (const el of expand(join(dir, f))) {
      const raw = /xterm-rows/.test(el.k);
      for (const [where, s] of [["", el.style], ...el.ps]) {
        for (const [p, v] of Object.entries(s)) {
          if (!COLOUR_PROPS.test(p) || typeof v !== "string") continue;
          for (const c of rgbs(v)) if (NR.has(c)) (raw ? found.raw : found.netrunner).add(`${NR.get(c)} ${p}${where ? ` ${where}` : ""} @ ${el.k.split(" > ").slice(-2).join(" > ")}`);
          if (p === "background-image" && /url\(/.test(v)) found.pictures++;
        }
        if (s["animation-name"] && s["animation-name"] !== "none" && !/xterm/.test(el.k)) found.animations.add(s["animation-name"]);
        if (s["text-shadow"] && s["text-shadow"] !== "none") found.glow++;
        if (s["text-transform"] === "uppercase") found.upper++;
      }
    }
    const line = [];
    if (found.netrunner.size) line.push(`netrunner ${found.netrunner.size}: ${[...found.netrunner].slice(0, 3).join("; ")}`);
    if (found.raw.size) line.push(`raw ${found.raw.size}`);
    if (found.pictures) line.push(`pictures ${found.pictures}`);
    if (found.animations.size) line.push(`animations ${[...found.animations].join(",")}`);
    if (found.glow) line.push(`glow ${found.glow}`);
    if (found.upper) line.push(`uppercase ${found.upper}`);
    total.netrunner += found.netrunner.size; total.raw += found.raw.size; total.pictures += found.pictures; total.animations += found.animations.size; total.glow += found.glow; total.upper += found.upper;
    if (found.netrunner.size || found.pictures || found.animations.size) bad++;
    if (line.length) console.log(`  ${f.replace(".styles.json", "")}: ${line.join(" | ")}`);
  }
}
console.log(`\ncaptures with a Netrunner colour, a picture or an animation: ${bad}; totals ${JSON.stringify(total)}`);
process.exit(bad ? 1 : 0);
