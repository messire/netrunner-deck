#!/usr/bin/env node
/**
 * Visual-regression capture for the browser stand-in (src/tauri.ts fakes Tauri).
 *
 *   node scripts/visual/capture.mjs --url http://localhost:5301 --out DIR [--dpr 1,1.25] [--only a,b] [--jobs 4] [--scenarios FILE] [--list]
 *     [--appearance '{"lexicon":"standard"}'] [--size 1100x700] [--png]
 *
 * For every scenario (scenarios.mjs) and device pixel ratio it writes
 *   DIR/<scenario>@<dpr>.png          the 1440x900 CSS-px viewport
 *   DIR/<scenario>@<dpr>.styles.json  every element's key, rect, computed style (no `--*`),
 *                                     ::before/::after/::placeholder, look-affecting attributes, own text
 *
 * Determinism: Playwright's fake clock (paused at a fixed instant, advanced only by
 * runFor in fixed chunks), a seeded Math.random, Resize/IntersectionObserver delivered only between
 * clock chunks, the CDP animation timeline at
 * playback rate 0 (set before navigation) with every finite animation finished and
 * every infinite one cancelled after each step, a fresh browser context (empty
 * localStorage) per scenario, fonts/network settled before each capture, caret hidden.
 * It only talks to the URL: nothing here reads the served tree's src/.
 *
 * --size WxH takes the place of every scenario's window; --png leaves the style dumps out (pictures to look at).
 *
 * --appearance JSON is merged into localStorage `deck.appearance` before the first load of every
 * scenario (after the scenario's own storage), e.g. to capture another lexicon or mode.
 */
import { mkdirSync, writeFileSync, rmSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { assertNoPageErrors, launchChrome, loadScenario, newScenarioPage, runStep, settle, warmUp } from "./standin.mjs";

const args = process.argv.slice(2);
const opt = (name, dflt) => { const i = args.indexOf(`--${name}`); return i >= 0 ? args[i + 1] : dflt; };
const flag = (name) => args.includes(`--${name}`);
const { scenarios, FIXED_TIME } = await import(opt("scenarios") ? pathToFileURL(resolve(opt("scenarios"))).href : "./scenarios.mjs");

if (flag("list")) { for (const s of scenarios) console.log(s.name); process.exit(0); }
const url = (opt("url") ?? "").replace(/\/$/, "");
const out = opt("out");
if (!url || !out) {
  console.error("usage: node capture.mjs --url http://localhost:PORT --out DIR [--dpr 1,1.25] [--only name,name] [--jobs 4] [--scenarios FILE] [--list] [--chrome /usr/bin/google-chrome] [--appearance JSON]");
  process.exit(2);
}
const dprs = String(opt("dpr", "1,1.25")).split(",").map(Number).filter((n) => n > 0);
const only = opt("only") ? new Set(opt("only").split(",").map((s) => s.trim()).filter(Boolean)) : null;
const jobs = Number(opt("jobs", "4"));
const [width, height] = String(opt("size", "")).split("x").map(Number);
const size = width && height ? { width, height } : null;
// --appearance '{"theme":"plain-fixture","mode":"light","lexicon":"standard"}': merged into the stored
// look (localStorage deck.appearance) every scenario starts with, e.g. to capture the test fixture.
// Without it nothing is stored and Deck shows its default (Netrunner Dark), as the baselines do.
const chrome = opt("chrome", process.env.CHROME_PATH || "/usr/bin/google-chrome");
const appearance = opt("appearance") ? JSON.parse(opt("appearance")) : null;
const selected = scenarios.filter((s) => !only || only.has(s.name));
if (only) for (const n of only) if (!scenarios.some((s) => s.name === n)) { console.error(`unknown scenario: ${n}`); process.exit(2); }
mkdirSync(out, { recursive: true });

const browser = await launchChrome(chrome);
await warmUp(browser, url);

/**
 * Page-side style dump. Lossless delta encoding to keep files small:
 *   el.s = props whose computed value differs from the parent element's (the root holds everything),
 *   pseudo.s = props that differ from its host element's.
 * compare.mjs rebuilds the full maps from those deltas.
 */
const dumpStyles = () => {
  const SKIP = new Set(["HEAD", "SCRIPT", "STYLE", "LINK", "META", "TITLE", "NOSCRIPT", "TEMPLATE"]);
  const full = (cs) => { const m = {}; for (let i = 0; i < cs.length; i++) { const k = cs[i]; if (!k.startsWith("--")) m[k] = cs.getPropertyValue(k); } return m; };
  const delta = (m, base) => { const d = {}; for (const k in m) if (!base || base[k] !== m[k]) d[k] = m[k]; if (base) for (const k in base) if (!(k in m)) d[k] = null; return d; };
  const mask = (v) => v.replace(/built [^\n]*/g, "built <masked>");
  const r2 = (n) => Math.round(n * 100) / 100;
  const out = [];
  const index = new Map();
  const fulls = new Map();
  const walk = (el, parentKey, parentIdx) => {
    if (SKIP.has(el.tagName)) return;
    const tag = el.tagName.toLowerCase();
    const cls = typeof el.className === "string" ? el.className.trim().split(/\s+/).filter(Boolean) : (el.getAttribute("class") ?? "").trim().split(/\s+/).filter(Boolean);
    const sib = el.parentElement ? [...el.parentElement.children].filter((c) => !SKIP.has(c.tagName)).indexOf(el) : 0;
    const key = `${parentKey ? `${parentKey} > ` : ""}${tag}${el.id ? `#${el.id}` : ""}${cls.map((c) => `.${c}`).join("")}:${sib}`;
    const cs = getComputedStyle(el);
    const f = full(cs);
    const rect = el.getBoundingClientRect();
    const attrs = {};
    for (const a of el.attributes) {
      if (/^(class|style|role|title|disabled|hidden|inert|placeholder|type|open|checked|selected|readonly|contenteditable|tabindex|href|src|width|height|viewBox|d|fill|stroke|points|x|y|cx|cy|r|rx|ry|x1|x2|y1|y2|transform)$/.test(a.name) || a.name.startsWith("aria-") || a.name.startsWith("data-")) attrs[a.name] = mask(a.value);
    }
    if ("value" in el && (tag === "input" || tag === "textarea" || tag === "select")) attrs["[value]"] = String(el.value);
    if (tag === "input" && (el.type === "checkbox" || el.type === "radio")) attrs["[checked]"] = String(el.checked);
    if (document.activeElement === el) attrs["[focused]"] = "true";
    const text = [...el.childNodes].filter((n) => n.nodeType === 3).map((n) => n.textContent).join("");
    const rec = { k: key, p: parentIdx, r: [r2(rect.x), r2(rect.y), r2(rect.width), r2(rect.height)], s: delta(f, parentIdx >= 0 ? fulls.get(parentIdx) : null), a: attrs };
    if (text.trim()) rec.t = mask(text);
    if (el.scrollTop || el.scrollLeft) rec.sc = [el.scrollTop, el.scrollLeft];
    const pseudos = {};
    for (const ps of ["::before", "::after", "::marker", "::placeholder"]) {
      if (ps === "::placeholder" && !el.hasAttribute("placeholder")) continue;
      if (ps === "::marker" && cs.display !== "list-item") continue;
      const pcs = getComputedStyle(el, ps);
      if ((ps === "::before" || ps === "::after") && (pcs.content === "none" || pcs.content === "normal")) continue;
      pseudos[ps] = delta(full(pcs), f);
    }
    if (Object.keys(pseudos).length) rec.ps = pseudos;
    const idx = out.length;
    out.push(rec);
    fulls.set(idx, f);
    index.set(el, idx);
    for (const c of el.children) walk(c, key, idx);
    // An element's full map is only needed while its children are walked.
    fulls.delete(idx);
  };
  walk(document.documentElement, "", -1);
  return { url: location.href, viewport: [innerWidth, innerHeight], dpr: devicePixelRatio, elements: out };
};

const results = [];
const t0 = Date.now();
const tasks = dprs.flatMap((dpr) => selected.map((sc) => ({ sc, dpr })));
let next = 0;
async function worker() {
  while (next < tasks.length) {
    const { sc, dpr } = tasks[next++];
    await captureOne(sc, dpr);
  }
}
await Promise.all(Array.from({ length: Math.max(1, Math.min(jobs, tasks.length)) }, worker));
await browser.close();
results.sort((a, b) => a.name.localeCompare(b.name));

/** A scenario that throws (a step, its `expect`, a stalled screenshot) is run again from scratch, up to 3 times. */
async function captureOne(sc, dpr) {
  for (let attempt = 1; attempt <= 3; attempt++) {
    const r = await attemptOne(sc, dpr, attempt === 3);
    if (r) return;
    console.log(`retry ${sc.name}@${dpr} (attempt ${attempt + 1})`);
  }
}

async function attemptOne(sc, dpr, last) {
    const started = Date.now();
    const name = `${sc.name}@${dpr}`;
    const { context, page, ctx, errors } = await newScenarioPage(browser, dpr, size ?? sc.size);
    try {
      await loadScenario(page, ctx, sc, { url, appearance, fixedTime: FIXED_TIME });
      for (const [i, step] of (sc.steps ?? []).entries()) {
        try { await runStep(page, ctx, step); } catch (e) { throw new Error(`step ${i} ${JSON.stringify(step)}: ${String(e.message).split("\n")[0]}`); }
      }
      await settle(page, ctx, 0);
      for (const sel of [].concat(sc.expect ?? [])) {
        if (!(await page.locator(sel).first().isVisible())) throw new Error(`expected ${sel} to be visible`);
      }
      // A page error (or Vite re-optimising under the page) makes the attempt fail: retried.
      assertNoPageErrors(errors, "after the steps");
      const styles = flag("png") ? { elements: [] } : await page.evaluate(dumpStyles);
      styles.scenario = sc.name;
      if (!flag("png")) writeFileSync(resolve(out, `${name}.styles.json`), JSON.stringify(styles));
      // A screenshot can stall under load (it waits for a frame); retry once.
      const shot = () => page.screenshot({ path: resolve(out, `${name}.png`), caret: "hide", animations: "allow", scale: "device", timeout: 15_000 });
      await shot().catch(() => shot());
      results.push({ name, ok: true, ms: Date.now() - started, elements: styles.elements.length });
      console.log(`ok   ${name}  ${styles.elements.length} elements  ${Date.now() - started} ms`);
      rmSync(resolve(out, `${name}.FAILED.png`), { force: true });
      return true;
    } catch (e) {
      console.log(`${last ? "FAIL" : "err "} ${name}: ${String(e.message ?? e).split("\n")[0]}`);
      if (!last) return false;
      results.push({ name, ok: false, error: String(e.message ?? e) });
      // No stale capture of an earlier run may stand in for this one.
      rmSync(resolve(out, `${name}.png`), { force: true });
      rmSync(resolve(out, `${name}.styles.json`), { force: true });
      try { await page.screenshot({ path: resolve(out, `${name}.FAILED.png`), timeout: 10_000 }); } catch { /* page gone */ }
      return true;
    } finally {
      await context.close();
    }
}
const failed = results.filter((r) => !r.ok);
writeFileSync(resolve(out, "capture.json"), JSON.stringify({ url, dprs, total_ms: Date.now() - t0, results }, null, 1));
console.log(`\n${results.length - failed.length}/${results.length} captured into ${out} in ${((Date.now() - t0) / 1000).toFixed(1)} s`);
process.exit(failed.length ? 1 : 0);
