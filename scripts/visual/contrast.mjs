#!/usr/bin/env node
/**
 * Measures the contrast of TELEMETRY and System Health as they are painted (#224), in every look.
 *
 *   node scripts/visual/contrast.mjs --url http://localhost:PORT [--md FILE] [--json FILE] [--only SCENE,…] [--jobs 4] [--chrome PATH]
 *
 * Text: its colour with the opacity of all its ancestors, over the pixels under its own lines, taken from a picture in
 * which no letter is painted: so every layer, gradient and backdrop counts. Graphics: their paint over a picture without
 * them. Focus: the ring over the pixels it covers, element by element, set by the keyboard. A pair counts by the ground
 * that a tenth of its pixels is at least as bad as: single dots of a pattern do not decide.
 * Besides: a copy button over its name, and a screen wider than its window.
 * Exit 1 when something that carries meaning is under its threshold (text 4.5, graphics and focus 3).
 */
import { writeFileSync } from "node:fs";
import { decodePng } from "./png.mjs";
import { FIXED_TIME, scenarios as telemetry } from "./scenarios-telemetry.mjs";
import { scenarios as health } from "./scenarios-health.mjs";
import { assertNoPageErrors, launchChrome, loadScenario, newScenarioPage, runStep, settle, warmUp } from "./standin.mjs";

const args = process.argv.slice(2);
const opt = (name, dflt) => { const i = args.indexOf(`--${name}`); return i >= 0 ? args[i + 1] : dflt; };
const url = (opt("url") ?? "").replace(/\/$/, "");
if (!url) { console.error("usage: node contrast.mjs --url http://localhost:PORT [--md FILE] [--json FILE] [--only SCENE,…] [--jobs 4]"); process.exit(2); }

const LOOKS = [["netrunner", "dark"], ["zen", "light"], ["zen", "dark"], ["classic", "light"], ["classic", "dark"]];
const WIDTHS = [1100, 1440];
const TARGET = { text: 4.5, graphic: 3, focus: 3 };
const SCENES = ["telemetry-bot-narrow", "telemetry-late", "telemetry-bot-proofs", "telemetry-waste", "telemetry-waste-narrow", "health-mixed", "health-stale"].map((name) => [...telemetry, ...health].find((s) => s.name === name));
/** High enough that nothing has to be scrolled to. */
const HEIGHT = 3200;

/** Selector and the property it is painted with; or the other element, or the pseudo-element, that holds its paint. */
const GRAPHICS = [
  [".uc-fill", "backgroundColor"], [".uc-mark", "backgroundColor"], [".uc-col.none", "::before"], [".uc-lead polyline", "stroke"],
  [".tm-open .ui-fold", "color"], [".share-bar .ui-scale i.on", "backgroundColor"],
  [".tw-item:not(:focus-visible)", "borderLeftColor"],
  [".hl-station .ui-state", "color"], [".hl-station:is(.slow,.bad)", "borderLeftColor"], [".hl-chain .ui-scale i.on", "backgroundColor"], [".hl-fig .ui-scale i.on", "backgroundColor"], [".hl-cols", "fill"], [".hl-peak", "stroke", "fill"], [".hl-line", "stroke"], [".hl-limit", "stroke"], [".hl-gap", ".hl-hatch"],
  [".hl-key.col", "backgroundColor"], [".hl-key.line", "backgroundColor"], [".hl-key.peak", "borderTopColor", "backgroundColor"], [".hl-key.limit", "borderTopColor"], [".hl-key.gap", "backgroundImage"],
  [".hl-shape", "fill"], [".hl-at.trouble", "stroke"],
];
/** Painted, and nothing is lost without them: what they say stands beside them as text or shape. Listed, not judged. */
const DECORATIVE = [
  [".uc-line", "borderTopColor", "the lines of the axis: its figures are text"], [".uc-col:not(.none) .uc-empty", "backgroundColor", "the empty part of a column: the lit part and the mark say it"],
  [".share-bar .ui-scale i:not(.on)", "backgroundColor", "the unlit part of a share: the figure beside it"], [".tm-row", "borderBottomColor", "rules between rows"],
  [".hl-tick", "stroke", "the lines of the time axis: its times are text"], [".hl-band", "fill", "the ground of a slow time: its line, its mark and the list of events"],
  [".hl-at:not(.trouble)", "stroke", "the lines under the marks: the marks are shapes"],
];
const FOCUS = [".hs-mode button.on", ".hs-mode button:not(.on)", ".tm-pick button.on", ".tm-by .ui-row.sel", ".tm-by .ui-row:not(.sel)", ".tm-range", ".tm-gaps button", ".uc-col[tabindex='0']", ".tm-open", ".tm-copy", ".tw-item",
  ".hl-node", ".ui-choice [aria-checked=true]", ".ui-choice [aria-checked=false]", ".hl-detail", ".hl-over"];
const HOVER = [".tw-item", ".tm-row:not(.sub) .tm-open", ".tm-copy", ".tm-by .ui-row:not(.sel)", ".tm-pick button.on", ".hs-mode button:not(.on)", ".tm-gaps button", ".ui-choice [aria-checked=false]"];

/** Page-side helpers, once per page. */
const helpers = () => {
  const colour = (s) => {
    const m = /rgba?\(([^)]+)\)/.exec(s), c = /color\(srgb ([^)]+)\)/.exec(s);
    const n = (m ?? c)?.[1].split(/[\s,/]+/).filter(Boolean).map(Number);
    return n && [...n.slice(0, 3).map((x) => (m ? x : x * 255)), n[3] ?? 1];
  };
  const opacity = (el) => { let o = 1; for (let e = el; e; e = e.parentElement) o *= Number(getComputedStyle(e).opacity); return o; };
  /** The part of a box that no ancestor cuts off. */
  const seen = (el, r) => {
    let [x0, y0, x1, y1] = [Math.max(0, r.left), Math.max(0, r.top), Math.min(innerWidth, r.right), Math.min(innerHeight, r.bottom)];
    for (let e = el; e && e !== document.body; e = e.parentElement) {
      if (getComputedStyle(e).overflowX === "visible") continue;
      const b = e.getBoundingClientRect();
      [x0, y0, x1, y1] = [Math.max(x0, b.left), Math.max(y0, b.top), Math.min(x1, b.right), Math.min(y1, b.bottom)];
    }
    return x1 - x0 >= 1 && y1 - y0 >= 0.5 ? [x0, y0, x1, y1] : null;
  };
  /** Of a field: without its edge and the sign at its end. */
  const inset = (el) => { const r = el.getBoundingClientRect(); return { left: r.left + 4, top: r.top + 4, right: r.right - 26, bottom: r.bottom - 4 }; };
  const named = (e) => { const c = [...e.classList].filter((x) => !/^(sp|on|is-)/.test(x)).slice(0, 3); return c.length ? `.${c.join(".")}` : e.tagName.toLowerCase(); };
  const path = (el) => { const out = [named(el)]; for (let e = el.parentElement; e && out.length < 3 && !(out.length > 1 && out[0].startsWith(".")); e = e.parentElement) out.unshift(named(e)); return out.join(" "); };
  const texts = (within) => {
    const out = [];
    for (const root of within ? [within] : document.querySelectorAll(".telemetry,.ui-tip")) {
      const walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
      for (let n = walk.nextNode(); n; n = walk.nextNode()) {
        const el = n.parentElement, s = getComputedStyle(el);
        if (!n.data.trim() || el.closest("option,.is-off") || s.visibility !== "visible") continue;
        const range = document.createRange(); range.selectNodeContents(n);
        // A line box is higher than its letters: a brush stroke as high as them ends within it.
        const boxes = [...range.getClientRects()].map((r) => seen(el, { left: r.left, right: r.right, top: r.top + r.height * 0.15, bottom: r.bottom - r.height * 0.15 })).filter(Boolean), o = opacity(el);
        if (boxes.length && o > 0.05) out.push({ key: path(el), text: n.data.trim().slice(0, 40), paint: colour(s.color), o, boxes, off: !!el.closest(":disabled,[aria-disabled=true]") });
      }
      for (const el of root.querySelectorAll("select,input")) out.push({ key: path(el), text: el.value.slice(0, 40), paint: colour(getComputedStyle(el).color), o: opacity(el), boxes: [seen(el, inset(el))].filter(Boolean), off: el.disabled });
    }
    return out;
  };
  const graphics = (list) => list.flatMap(([sel, prop, more]) => [...document.querySelectorAll(sel)].map((el) => {
    const s = getComputedStyle(prop.startsWith(".") ? document.querySelector(prop) : el, prop.startsWith("::") ? prop : undefined);
    const none = (v) => !v || v === "none" || (colour(v)?.[3] ?? 0) === 0;
    let paint = s[prop.startsWith(".") ? "fill" : prop.startsWith("::") ? "backgroundImage" : prop], own = 1;
    if (none(paint) || (prop === "borderTopColor" && s.borderTopStyle === "none")) { paint = s[more]; own = more === "fill" ? Number(s.fillOpacity) : 1; }
    const r = el.getBoundingClientRect(), line = { left: r.left, top: r.top, right: Math.max(r.right, r.left + 1), bottom: Math.max(r.bottom, r.top + 1) };
    const at = /^border(Left|Top|Bottom)/.exec(prop)?.[1];
    if (at === "Left") line.right = r.left + parseFloat(s.borderLeftWidth);
    if (at === "Bottom") line.top = r.bottom - 1;
    const box = seen(el, line), o = opacity(el) * own;
    return box && paint && colour(paint) && o > 0 ? { key: sel, text: "", paint: colour(paint), o, boxes: [box] } : null;
  }).filter(Boolean));
  const ring = (el) => {
    const s = getComputedStyle(el), after = getComputedStyle(el, "::after"), r = el.getBoundingClientRect();
    const solid = s.outlineStyle !== "none" && parseFloat(s.outlineWidth) > 0;
    const inner = after.content !== "none" && after.borderTopStyle !== "none";
    const by = solid ? parseFloat(s.outlineOffset) + 0.5 : inner ? -parseFloat(after.top) - 0.5 : -0.5;
    // The edge the ring takes, a pixel wide.
    const [x0, y0, x1, y1] = [r.left - by, r.top - by, r.right + by, r.bottom + by];
    return { paint: colour(solid ? s.outlineColor : inner ? after.borderTopColor : s.borderTopColor), o: opacity(el), boxes: [[x0, y0, x1, y0 + 1], [x0, y1 - 1, x1, y1], [x0, y0, x0 + 1, y1], [x1 - 1, y0, x1, y1]] };
  };
  const layout = () => {
    const out = [], root = document.querySelector(".telemetry");
    if (root.scrollWidth > root.clientWidth + 1) out.push(`the screen is ${root.scrollWidth - root.clientWidth} px wider than its window`);
    for (const b of document.querySelectorAll(".tm-copy")) {
      const name = b.parentElement.querySelector(".tm-open>span"), range = document.createRange(), r = b.getBoundingClientRect(); range.selectNodeContents(name);
      const over = [...range.getClientRects()].map((t) => seen(name, t)).filter(Boolean).some(([x0, y0, x1, y1]) => Math.min(x1, r.right) - Math.max(x0, r.left) > 0.5 && Math.min(y1, r.bottom) - Math.max(y0, r.top) > 0.5);
      if (over) out.push(`the copy button is over the name "${name.textContent}"`);
    }
    return out;
  };
  window.__contrast = { texts, graphics, ring, layout };
};

const lum = ([r, g, b]) => { const f = (v) => { const c = v / 255; return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4; }; return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(b); };
/** The ratio that a tenth of the pixels under the paint is at or below. */
function ratio({ paint, o, boxes }, { width, height, px, x: left, y: top }) {
  const all = [], alpha = paint[3] * o;
  for (const box of boxes) {
    const [x0, y0, x1, y1] = [box[0] - left, box[1] - top, box[2] - left, box[3] - top];
    const [a, b, c, d] = [Math.max(0, Math.floor(x0)), Math.max(0, Math.floor(y0)), Math.min(width, Math.max(Math.floor(x0) + 1, Math.floor(x1))), Math.min(height, Math.max(Math.floor(y0) + 1, Math.floor(y1)))];
    const dx = Math.max(1, Math.floor((c - a) / 60)), dy = Math.max(1, Math.floor((d - b) / 20));
    for (let y = b; y < d; y += dy) for (let x = a; x < c; x += dx) {
      const i = (y * width + x) * 4, bg = [px[i], px[i + 1], px[i + 2]];
      const [p, q] = [lum(bg.map((v, k) => paint[k] * alpha + v * (1 - alpha))), lum(bg)];
      all.push([(Math.max(p, q) + 0.05) / (Math.min(p, q) + 0.05), bg]);
    }
  }
  if (!all.length) return null;
  all.sort((p, q) => p[0] - q[0]);
  const [r, bg] = all[Math.floor(all.length / 10)];
  const hex = (v) => `#${v.map((n) => Math.round(n).toString(16).padStart(2, "0")).join("")}`;
  return { ratio: Math.floor(r * 100) / 100, ink: hex(bg.map((v, k) => paint[k] * alpha + v * (1 - alpha))), ground: hex(bg) };
}

/** A notice over the page for a while: it is no part of what it covers. */
const NO_TEXT = ".notices{display:none!important}*{-webkit-text-fill-color:transparent!important;text-shadow:none!important}";
/** The window down to where its screen ends, or one box of it; `x`, `y`: where the picture stands. */
async function shoot(page, css, box) {
  const tag = await page.addStyleTag({ content: css });
  const clip = await page.evaluate((b) => {
    if (b) return { x: Math.max(0, Math.floor(b.x) - 1), y: Math.max(0, Math.floor(b.y) - 1), width: Math.ceil(b.width) + 3, height: Math.ceil(b.height) + 3 };
    const all = document.querySelector(".telemetry");
    return { x: 0, y: 0, width: innerWidth, height: Math.min(innerHeight, Math.ceil(Math.max(...[...all.querySelectorAll("*")].map((e) => e.getBoundingClientRect().bottom))) + 8) };
  }, box);
  const png = decodePng(await page.screenshot({ clip, caret: "hide", animations: "allow", scale: "css", timeout: 15_000 }));
  await tag.evaluate((el) => el.remove());
  return { ...png, x: clip.x, y: clip.y };
}

const found = [], laid = [];
/** One page for all widths: loading is what takes the time. */
async function open(browser, [theme, mode], sc) {
  const { context, page, ctx, errors } = await newScenarioPage(browser, 1, { width: WIDTHS[0], height: HEIGHT });
  try {
    // One set of words for all, so that the same things are compared.
    await loadScenario(page, ctx, sc, { url, appearance: { theme, mode, lexicon: "standard" }, fixedTime: FIXED_TIME });
    await page.evaluate(helpers);
    for (const width of WIDTHS) {
      await page.setViewportSize({ width, height: HEIGHT });
      for (const step of width === WIDTHS[0] ? sc.steps : sc.steps.filter((s) => s.focus || s.press)) await runStep(page, ctx, { ...step, wait: 100 });
      await settle(page, ctx, 200);
      await measure(page, ctx, `${theme} ${mode}`, width, sc.name);
    }
    assertNoPageErrors(errors, "while measuring");
  } finally { await context.close(); }
}
async function measure(page, ctx, look, width, scene) {
  const put = (kind, list, png) => { for (const t of list) { const r = ratio(t, png); if (r) found.push({ look, width, scene, kind, key: t.key, text: t.text ?? "", off: !!t.off, note: t.note, ...r }); } };
  const bare = await shoot(page, NO_TEXT);
  put("text", await page.evaluate(() => window.__contrast.texts()), bare);
  const ground = await shoot(page, `${NO_TEXT}${GRAPHICS.map(([s]) => s).filter((s) => s !== ".hl-station" && s !== ".tw-item:not(:focus-visible)").join(",")}{visibility:hidden!important}:is(.hl-station,.tw-item){border-left-color:transparent!important}`);
  put("graphic", await page.evaluate((l) => window.__contrast.graphics(l), GRAPHICS), ground);
  const plain = await shoot(page, `${NO_TEXT}${DECORATIVE.map(([s]) => s).filter((s) => s !== ".tm-row").join(",")}{visibility:hidden!important}`);
  for (const [sel, prop, note] of DECORATIVE) put("decorative", (await page.evaluate((l) => window.__contrast.graphics(l), [[sel, prop]])).map((g) => ({ ...g, note })), plain);
  for (const what of await page.evaluate(() => window.__contrast.layout())) laid.push(`${look}, ${width}, ${scene}: ${what}`);

  for (const sel of HOVER) {
    const el = page.locator(sel).first();
    if (!(await el.count()) || (await el.isDisabled())) continue;
    if (sel === ".tm-copy") await page.locator(".tm-who.named").first().hover();
    await el.hover({ timeout: 3000 });
    await settle(page, ctx, 200);
    const png = await shoot(page, NO_TEXT, await el.boundingBox());
    put("text", (await el.evaluate((e) => window.__contrast.texts(e))).map((t) => ({ ...t, key: `${sel} (hover)` })), png);
  }
  await page.mouse.move(0, 0);
  await page.keyboard.press("Tab"); // from here on a focus shows
  await page.evaluate(() => document.activeElement?.blur());
  await settle(page, ctx, 100);
  const rest = await shoot(page, ".notices{display:none!important}");
  put("focus", await page.evaluate((all) => all.flatMap((sel) => {
    const e = document.querySelector(`${sel}:enabled, ${sel}[tabindex]`);
    e?.focus({ preventScroll: true });
    return e?.matches(":focus-visible") ? [{ ...window.__contrast.ring(e), key: sel }] : [];
  }), FOCUS), rest);
  await settle(page, ctx, 0);
  // The form of the period: its own words and fields.
  if (scene !== "telemetry-late") return;
  await runStep(page, ctx, { click: ".tm-range", wait: 200 });
  const form = page.locator(".tm-ask");
  // A date field marks the part the keyboard is in, in the browser's own colours.
  await page.evaluate(() => document.activeElement?.blur());
  const png = await shoot(page, NO_TEXT);
  put("text", await form.evaluate((e) => window.__contrast.texts(e)), png);
  put("focus", [{ ...(await form.locator("input").first().evaluate((e) => { e.focus(); return window.__contrast.ring(e.closest("label")); })), key: ".tm-ask input" }], png);
  await runStep(page, ctx, { press: "Escape", wait: 100 });
}

const from = Date.now(), only = opt("only")?.split(",");
const browser = await launchChrome(opt("chrome", process.env.CHROME_PATH || "/usr/bin/google-chrome"));
await warmUp(browser, url);
const tasks = LOOKS.flatMap((look) => SCENES.filter((s) => !only || only.includes(s.name)).map((s) => [look, s]));
const failed = [];
await Promise.all(Array.from({ length: Number(opt("jobs", "4")) }, async () => {
  for (let t = tasks.shift(); t; t = tasks.shift()) await open(browser, ...t).catch((e) => failed.push(`${t[0].join(" ")}, ${t[1].name}: ${String(e.message ?? e).split("\n")[0]}`));
}));
await browser.close();

// ---- the report: the worst of each thing in each look, over scenes and widths ---------------------------
const names = LOOKS.map((l) => l.join(" "));
const table = (kind, off = false) => {
  const rows = new Map();
  for (const f of found) if (f.kind === kind && f.off === off) { const r = rows.get(f.key) ?? {}, was = r[f.look]; if (!was || f.ratio < was.ratio) r[f.look] = f; rows.set(f.key, r); }
  const worst = (r) => Math.min(...Object.values(r).map((f) => f.ratio));
  return [...rows].sort((a, b) => worst(a[1]) - worst(b[1]));
};
const low = (kind) => table(kind).filter(([, r]) => Object.values(r).some((f) => f.ratio < TARGET[kind]));
const cell = (f, target) => (f ? `${f.ratio < target ? `**${f.ratio.toFixed(2)}**` : f.ratio.toFixed(2)} ${f.ink} on ${f.ground}` : "");
const print = (title, rows, target) => [`## ${title}`, "", `| what | ${names.join(" | ")} |`, `|---|${names.map(() => "---").join("|")}|`, ...rows.map(([k, r]) => `| \`${k}\`${Object.values(r)[0].text ? ` "${Object.values(r)[0].text.replaceAll("|", "/")}"` : ""}${Object.values(r)[0].note ? ` (${Object.values(r)[0].note})` : ""} | ${names.map((n) => cell(r[n], target)).join(" | ")} |`), ""];
const counts = Object.entries(TARGET).map(([k, t]) => `${k} under ${t}: ${low(k).length} of ${table(k).length}`).join(", ");
const md = [
  ...print("Text, the 25 worst", table("text").slice(0, 25), TARGET.text), ...print("Graphics that carry meaning", table("graphic"), TARGET.graphic), ...print("Focus", table("focus"), TARGET.focus),
  ...print("Decorative, not judged", table("decorative"), 0), ...print("Disabled, not judged", table("text", true), 0), "## Layout", "", ...(laid.length ? laid.map((l) => `- ${l}`) : ["- nothing over a name, nothing wider than the window"]), "",
].join("\n");
if (opt("md")) writeFileSync(opt("md"), md); else console.log(md);
if (opt("json")) writeFileSync(opt("json"), JSON.stringify(found));
for (const f of failed) console.log(`FAIL ${f}`);
console.log(`${counts}, layout: ${laid.length}, ${found.length} pairs in ${((Date.now() - from) / 1000).toFixed(0)} s`);
process.exit(failed.length || laid.length || Object.keys(TARGET).some((k) => low(k).length) ? 1 : 0);
