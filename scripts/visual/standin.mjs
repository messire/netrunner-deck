/**
 * The browser stand-in of Deck under a fake clock: what capture.mjs (visual regression) and
 * behaviour.mjs (dialog behaviour) share. A page loaded with `loadScenario` is deterministic:
 * the clock moves only through `settle`, Math.random is seeded, observers and scroll events
 * are delivered only between clock chunks (see README.md, Determinism).
 */
import { chromium } from "playwright-core";

export const VIEW = { width: 1440, height: 900 };
export const CHUNK = 100; // fake ms per clock step
export const SETTLE = 600; // fake ms after each step unless the step says otherwise
export const LOAD = 2500; // fake ms after navigation

// Flags that take scheduling and GPU variance out of the raster.
export const launchChrome = (chrome) => chromium.launch({
  executablePath: chrome,
  headless: true,
  ignoreDefaultArgs: ["--hide-scrollbars"],
  args: [
    "--no-sandbox", "--force-color-profile=srgb", "--disable-gpu", "--disable-lcd-text", "--font-render-hinting=none",
    "--disable-partial-raster", "--disable-skia-runtime-opts", "--disable-threaded-animation", "--disable-threaded-scrolling",
    "--disable-checker-imaging", "--disable-image-animation-resync", "--disable-features=PaintHolding",
    "--disable-background-timer-throttling",
    "--disable-renderer-backgrounding", "--disable-backgrounding-occluded-windows",
    "--disable-component-update", "--disable-background-networking", "--no-first-run", "--disable-sync", "--disable-default-apps",
  ],
});

/** Page-side: seeded Math.random, a marker for the init. Runs before any page script. */
export const initScript = (seed) => {
  let s = seed >>> 0;
  Math.random = () => { s = (s + 0x6d2b79f5) >>> 0; let t = s; t = Math.imul(t ^ (t >>> 15), t | 1); t ^= t + Math.imul(t ^ (t >>> 7), t | 61); return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
  if (window.crypto?.randomUUID) { let k = 0; crypto.randomUUID = () => `00000000-0000-4000-8000-${String(++k).padStart(12, "0")}`; }

  // ResizeObserver / IntersectionObserver deliver on real rendering frames, i.e. at a moment that
  // depends on wall-clock timing relative to the fake clock. xterm's fit is path dependent (its cell
  // height depends on the current row count), so that timing changed the terminal's rows between
  // runs. Here they are replaced by versions that deliver only when the harness flushes them
  // (window.__visFlushObservers, after every clock chunk), with sizes computed the same way.
  const ros = new Set(), ios = new Set();
  const num = (v) => parseFloat(v) || 0;
  const contentBox = (el) => {
    if (!el.isConnected || !(el instanceof Element)) return { w: 0, h: 0, bw: 0, bh: 0, x: 0, y: 0 };
    const cs = getComputedStyle(el);
    if (cs.display === "none" || cs.display === "contents") return { w: 0, h: 0, bw: 0, bh: 0, x: 0, y: 0 };
    if (el instanceof SVGGraphicsElement && typeof el.getBBox === "function") { const b = el.getBBox(); return { w: b.width, h: b.height, bw: b.width, bh: b.height, x: 0, y: 0 }; }
    const padX = num(cs.paddingLeft) + num(cs.paddingRight), padY = num(cs.paddingTop) + num(cs.paddingBottom);
    const brdX = num(cs.borderLeftWidth) + num(cs.borderRightWidth), brdY = num(cs.borderTopWidth) + num(cs.borderBottomWidth);
    let w = num(cs.width), h = num(cs.height);
    if (cs.boxSizing === "border-box") { w -= padX + brdX; h -= padY + brdY; }
    w = Math.max(0, w); h = Math.max(0, h);
    return { w, h, bw: w + padX + brdX, bh: h + padY + brdY, x: num(cs.paddingLeft), y: num(cs.paddingTop) };
  };
  class VisResizeObserver {
    constructor(cb) { this.cb = cb; this.targets = new Map(); ros.add(this); }
    observe(el) { if (!this.targets.has(el)) this.targets.set(el, "0x0"); }
    unobserve(el) { this.targets.delete(el); }
    disconnect() { this.targets.clear(); }
    collect() {
      const out = [];
      for (const [el, last] of this.targets) {
        const b = contentBox(el), key = `${b.w}x${b.h}`;
        if (key === last) continue;
        this.targets.set(el, key);
        const dpr = window.devicePixelRatio || 1;
        out.push({
          target: el, contentRect: new DOMRectReadOnly(b.x, b.y, b.w, b.h),
          contentBoxSize: [{ inlineSize: b.w, blockSize: b.h }], borderBoxSize: [{ inlineSize: b.bw, blockSize: b.bh }],
          devicePixelContentBoxSize: [{ inlineSize: Math.round(b.w * dpr), blockSize: Math.round(b.h * dpr) }],
        });
      }
      return out;
    }
  }
  const RealIO = window.IntersectionObserver;
  class VisIntersectionObserver {
    constructor(cb, opts = {}) {
      this.cb = cb; this.root = opts.root ?? null; this.rootMargin = opts.rootMargin ?? "0px";
      this.thresholds = [].concat(opts.threshold ?? 0).sort((a, b) => a - b); this.targets = new Map();
      if (this.root) return new RealIO(cb, opts);
      ios.add(this);
    }
    observe(el) { if (!this.targets.has(el)) this.targets.set(el, null); }
    unobserve(el) { this.targets.delete(el); }
    disconnect() { this.targets.clear(); }
    takeRecords() { return []; }
    collect() {
      const out = [];
      const vw = window.innerWidth, vh = window.innerHeight;
      for (const [el, last] of this.targets) {
        const r = el.isConnected ? el.getBoundingClientRect() : new DOMRect(0, 0, 0, 0);
        const x0 = Math.max(0, r.left), y0 = Math.max(0, r.top), x1 = Math.min(vw, r.right), y1 = Math.min(vh, r.bottom);
        const hit = el.isConnected && x1 >= x0 && y1 >= y0 && (r.width > 0 || r.height > 0);
        const area = r.width * r.height, inter = hit ? Math.max(0, x1 - x0) * Math.max(0, y1 - y0) : 0;
        const ratio = hit ? (area > 0 ? inter / area : 1) : 0;
        const idx = hit ? this.thresholds.filter((t) => ratio >= t).length : -1;
        const key = `${hit}:${idx}`;
        if (key === last) continue;
        this.targets.set(el, key);
        out.push({ target: el, isIntersecting: hit, intersectionRatio: ratio, boundingClientRect: r, intersectionRect: new DOMRectReadOnly(x0, y0, Math.max(0, x1 - x0), Math.max(0, y1 - y0)), rootBounds: new DOMRectReadOnly(0, 0, vw, vh), time: performance.now() });
      }
      return out;
    }
  }
  window.ResizeObserver = VisResizeObserver;
  window.IntersectionObserver = VisIntersectionObserver;
  // Scroll events are dispatched on real frames too (xterm and the app react to them): they are
  // held at the window in the capture phase and re-dispatched at the next flush.
  const scrolled = new Set();
  let replaying = false;
  window.addEventListener("scroll", (e) => { if (replaying) return; e.stopImmediatePropagation(); scrolled.add(e.target); }, true);
  const replayScrolls = () => {
    if (!scrolled.size) return false;
    const targets = [...scrolled]; scrolled.clear();
    replaying = true;
    try { for (const t of targets) t.dispatchEvent(new Event("scroll", { bubbles: t === document || t === window })); } finally { replaying = false; }
    return true;
  };
  window.__visFlushObservers = () => {
    let calls = 0;
    for (let pass = 0; pass < 20; pass++) {
      let any = false;
      if (replayScrolls()) { any = true; calls++; }
      for (const o of [...ros, ...ios]) {
        const entries = o.collect();
        if (!entries.length) continue;
        any = true; calls++;
        try { o.cb(entries, o); } catch (e) { console.error(e); }
      }
      if (!any) break;
    }
    return calls;
  };
};

/** Page-side: finish every finite animation (repeat: onfinish may start more), cancel infinite ones. */
export const freezeAnimations = () => {
  let finite = 0;
  const targets = new Set();
  const pass = () => {
    let infinite = 0;
    for (const a of document.getAnimations()) {
      const t = a.effect?.getComputedTiming?.();
      const end = t ? t.endTime : Infinity;
      if (Number.isFinite(end)) { if (a.playState !== "finished") { try { a.finish(); finite++; } catch { a.cancel(); } } }
      else if (a.playState !== "idle") { if (a.effect?.target) targets.add(a.effect.target); a.cancel(); infinite++; }
    }
    return infinite;
  };
  if (!pass()) return finite;
  // Infinite animations are cancelled (their element shows its un-animated style). A cancelled
  // transform/opacity animation can leave a composited layer whose raster (anti-aliasing) depends
  // on timing, so the elements are rebuilt from scratch: display:none and back, in this one task
  // (no frame in between: no observer fires, nothing is composited), and the animations that
  // restarts are cancelled / finished again. Elements holding the focus are left alone.
  for (const el of targets) {
    if (!el.isConnected || el.contains(document.activeElement)) continue;
    const had = el.hasAttribute("style"), prev = el.style.getPropertyValue("display"), prio = el.style.getPropertyPriority("display");
    const scrolled = [el, ...el.querySelectorAll("*")].filter((n) => n.scrollTop || n.scrollLeft).map((n) => [n, n.scrollTop, n.scrollLeft]);
    el.style.setProperty("display", "none", "important");
    void el.offsetWidth;
    if (prev) el.style.setProperty("display", prev, prio); else el.style.removeProperty("display");
    if (!had) el.removeAttribute("style");
    void el.offsetWidth;
    for (const [n, top, left] of scrolled) { n.scrollTop = top; n.scrollLeft = left; }
  }
  for (let i = 0; i < 5 && pass(); i++);
  return finite;
};

export async function settle(page, ctx, fakeMs) {
  for (let t = 0; t < fakeMs; t += CHUNK) {
    await page.clock.runFor(Math.min(CHUNK, fakeMs - t));
    await quiet(page, ctx);
  }
  // Animations started by the last timers: finish them until nothing new starts.
  for (let i = 0; i < 10; i++) {
    const n = await page.evaluate(freezeAnimations);
    await page.waitForTimeout(30);
    if (!n) break;
  }
  await quiet(page, ctx);
}

/** Real time: until no request is in flight and fonts are loaded, plus a few real frames for observers. */
export async function quiet(page, ctx) {
  const t0 = Date.now();
  while (ctx.inflight > 0 && Date.now() - t0 < 10_000) await page.waitForTimeout(15);
  await page.evaluate(() => document.fonts.ready.then(() => { window.__visFlushObservers?.(); }));
  await page.waitForTimeout(25);
  while (ctx.inflight > 0 && Date.now() - t0 < 10_000) await page.waitForTimeout(15);
}

export async function runStep(page, ctx, step) {
  const loc = (sel) => page.locator(sel).first();
  const o = { timeout: 5000 };
  if (step.click) await loc(step.click).click({ ...o, ...(step.position ? { position: step.position } : {}), ...(step.modifiers ? { modifiers: step.modifiers } : {}) });
  else if (step.dblclick) await loc(step.dblclick).dblclick(o);
  else if (step.rightClick) await loc(step.rightClick).click({ ...o, button: "right", ...(step.position ? { position: step.position } : {}) });
  else if (step.hover) await loc(step.hover).hover({ ...o, ...(step.position ? { position: step.position } : {}) });
  else if (step.focus) await loc(step.focus).focus(o);
  else if (step.fill) await loc(step.fill).fill(step.value, o);
  else if (step.press) await page.keyboard.press(step.press);
  else if (step.type !== undefined) await page.keyboard.type(step.type);
  else if (step.tab !== undefined) { for (let i = 0; i < step.tab; i++) await page.keyboard.press(step.shift ? "Shift+Tab" : "Tab"); }
  else if (step.mouse) await page.mouse.move(step.mouse[0], step.mouse[1]);
  else if (step.scrollIntoView) await loc(step.scrollIntoView).evaluate((el) => el.scrollIntoView({ block: "start", inline: "nearest" }));
  else if (step.scroll) await loc(step.scroll).evaluate((el, top) => { el.scrollTop = top; }, step.top ?? 0);
  else if (step.eval) await page.evaluate(step.eval);
  else if (step.waitFor) await loc(step.waitFor).waitFor({ state: step.state ?? "visible", timeout: 5000 });
  else if (step.wait === undefined) throw new Error(`unknown step ${JSON.stringify(step)}`);
  await settle(page, ctx, step.wait ?? step.settle ?? SETTLE);
}

/** A fresh browser context and page at this device pixel ratio, in a window of `size` (a scenario's own, else VIEW); `ctx.inflight` counts the requests in flight. */
export async function newScenarioPage(browser, dpr, size = VIEW) {
  const context = await browser.newContext({
    viewport: size, deviceScaleFactor: dpr, locale: "en-US", timezoneId: "UTC", colorScheme: "dark", reducedMotion: "no-preference",
    serviceWorkers: "block",
  });
  const ctx = { inflight: 0 };
  const page = await context.newPage();
  page.on("request", () => { ctx.inflight++; });
  page.on("requestfinished", () => { ctx.inflight--; });
  page.on("requestfailed", () => { ctx.inflight--; });
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e.message)));
  // Vite found a dependency late and re-optimised it: the page reloads, and one caught in between
  // can run two copies of a library (two solid-js: effects throw). Never a valid capture.
  page.on("console", (m) => { if (m.text().includes(VITE_REOPTIMISED)) errors.push(m.text()); });
  pageErrors.set(page, errors);
  return { context, page, ctx, errors };
}

const VITE_REOPTIMISED = "[vite] optimized dependencies changed";
const pageErrors = new WeakMap();

/** Thrown when a page has errors (or Vite re-optimised under it): the attempt does not count. */
export class PageErrors extends Error {
  constructor(where, errors) { super(`page errors ${where}: ${errors.join(" | ").slice(0, 300)}`); this.name = "PageErrors"; }
}
export const assertNoPageErrors = (errors, where) => { if (errors.length) throw new PageErrors(where, errors); };

/**
 * One throwaway load before any scenario: a dev server compiles modules and (re)optimises
 * dependencies on the first request, and a scenario page must not be the one that sees it.
 */
export async function warmUp(browser, url) {
  const context = await browser.newContext({ viewport: VIEW, serviceWorkers: "block" });
  try {
    const page = await context.newPage();
    await page.goto(`${url}/`, { waitUntil: "load", timeout: 60_000 });
    await page.waitForTimeout(1500);
    // A re-optimisation reloads the page; let it finish once more.
    await page.goto(`${url}/`, { waitUntil: "load", timeout: 60_000 });
    await page.waitForTimeout(500);
  } catch (e) {
    console.log(`warm-up: ${String(e.message ?? e).split("\n")[0]}`);
  } finally {
    await context.close();
  }
}

/**
 * Loads a scenario's start (its query, storage, `init`, the stored appearance) under the paused
 * fake clock, and lets its load time pass. Its steps are the caller's.
 */
export async function loadScenario(page, ctx, sc, { url, appearance = null, fixedTime }) {
  const context = page.context();
  await page.addInitScript(initScript, 0x5eed ^ [...sc.name].reduce((h, c) => (h * 31 + c.charCodeAt(0)) >>> 0, 7));
  if (sc.storage) await page.addInitScript((kv) => { if (!sessionStorage.getItem("__visSeeded")) { sessionStorage.setItem("__visSeeded", "1"); localStorage.clear(); for (const [k, v] of Object.entries(kv)) localStorage.setItem(k, v); } }, sc.storage);
  if (appearance) await page.addInitScript((a) => {
    if (sessionStorage.getItem("__visAppearance")) return;
    sessionStorage.setItem("__visAppearance", "1");
    let was = {};
    try { was = JSON.parse(localStorage.getItem("deck.appearance") ?? "{}") ?? {}; } catch { /* not JSON: replaced */ }
    localStorage.setItem("deck.appearance", JSON.stringify({ ...was, ...a }));
  }, appearance);
  if (sc.init) await page.addInitScript(sc.init);
  // pauseAt alone (it installs the fake clock): with install() first, the real milliseconds between
  // the two calls end up in performance.now()'s origin, which shifts timers against the 16 ms
  // animation-frame grid from run to run.
  await page.clock.pauseAt(sc.fixedTime ?? fixedTime);
  const cdp = await context.newCDPSession(page);
  await cdp.send("Animation.enable");
  await cdp.send("Animation.setPlaybackRate", { playbackRate: 0 });
  await page.goto(`${url}/${sc.query ?? ""}`, { waitUntil: "load" });
  // Every declared font face is loaded before the app's first timer runs (the clock is paused, so
  // nothing has rendered data yet): xterm measures its cell size when it opens, and a font that is
  // still loading then gave it run-to-run different line heights.
  await page.evaluate(() => Promise.all([...document.fonts].map((f) => f.load().catch(() => undefined))).then(() => document.fonts.ready).then(() => undefined));
  await quiet(page, ctx);
  await settle(page, ctx, sc.load ?? LOAD);
  assertNoPageErrors(pageErrors.get(page) ?? [], "while loading");
}
