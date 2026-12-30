#!/usr/bin/env node
/**
 * How long a sent message stops the window (#158): the production build of the browser stand-in in
 * Chrome, in real time, with a synthetic conversation. Started by hand, no test runs it.
 *
 *   node scripts/visual/chat-send.mjs [--root TREE] [--messages 20,850] [--lag 0,1500] [--runs 5]
 *     [--cpu 1] [--profile DIR] [--chrome PATH]
 *
 * TREE (another checkout, to compare with) is built with `vite build` and served from its files. For
 * each length of the chat and each `lag` (ms the stand-in's answer is late: a slow link) one page is
 * opened and `runs` messages are sent in it. During each, letters are typed and the wheel is turned.
 * Printed per case, median and max over the runs, in ms:
 *
 *   block      the longest task of the UI thread from Enter to the end of the run (0: none over 50)
 *   busy       all such long tasks together
 *   shown      Enter until the frame that has the message, dimmed
 *   input      the slowest key or wheel event during it, from the press to the next frame
 *   confirmed  Enter until the stand-in has taken it (its delay is the stand-in's, not a network's)
 *
 * and script / style / layout / paint: the UI thread's time by kind from Enter to the end of the run,
 * the stand-in's own work (JSON, timers) is part of `script`. It exits 1 when a message is lost or
 * doubled, a typed letter is missing, the wheel did not move the chat, or the place read and the words
 * marked further up change while a message is sent and answered.
 * --profile DIR builds without minifying, takes one run per case and writes a CPU profile
 * (`.cpuprofile`, opens in DevTools) with the heaviest functions; its times are not to be compared.
 */
import { createServer } from "node:http";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, normalize, resolve } from "node:path";
import { build } from "vite";
import { chromium } from "playwright-core";

const args = process.argv.slice(2);
const opt = (name, dflt) => { const i = args.indexOf(`--${name}`); return i >= 0 ? args[i + 1] : dflt; };
const list = (name, dflt) => String(opt(name, dflt)).split(",").map(Number);
const root = resolve(opt("root", "."));
const profile = opt("profile") && resolve(opt("profile"));
const runs = profile ? 1 : Number(opt("runs", "5"));

// ---- the build, served as files ------------------------------------------------------------
const dist = join(root, ".local/chat-send", profile ? "names" : "dist");
process.chdir(root); // vite.config.ts asks git where it stands
await build({ root, define: { "import.meta.env.DEV": "true" }, configFile: join(root, "vite.config.ts"), logLevel: "error", build: { outDir: dist, emptyOutDir: true, sourcemap: false, ...(profile ? { minify: false } : {}) } });
const TYPES = { html: "text/html", js: "text/javascript", css: "text/css", woff2: "font/woff2", png: "image/png", svg: "image/svg+xml", webp: "image/webp" };
const server = createServer((req, res) => {
  const path = normalize(decodeURIComponent(new URL(req.url, "http://x").pathname)).replace(/^[\\/]+/, "") || "index.html";
  try { const body = readFileSync(join(dist, path)); res.setHeader("Content-Type", TYPES[path.split(".").pop()] ?? "application/octet-stream"); res.end(body); } catch { res.statusCode = 404; res.end(); }
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const url = `http://127.0.0.1:${server.address().port}`;

// ---- a conversation of `n` messages: words, lists, code, tables, steps ----------------------
function conversation(n) {
  const out = [];
  const at = () => new Date(Date.UTC(2026, 10, 1) + out.length * 20_000).toISOString();
  const say = (type, content, o = {}) => out.push(JSON.stringify({ type, uuid: `l${out.length}`, timestamp: at(), message: type === "user" ? { content } : { id: `m${out.length}`, content, usage: { input_tokens: 9000 + out.length } }, ...o }));
  const words = (k, i) => Array.from({ length: k }, (_, j) => ["the", "pane", "reads", "a", "page", "of", "history", "and", "keeps", "its", "place"][(i * 7 + j * 3) % 11]).join(" ");
  const bodies = [
    (i) => `Step ${i}: ${words(30, i)}.\n\n- ${words(8, i)}\n- **${words(3, i)}** and \`code${i}\`\n- ${words(12, i)}`,
    (i) => `${words(45, i)}.\n\n\`\`\`ts\nconst x${i} = read(${i});\nif (x${i}) show(x${i}, "${words(3, i)}");\n\`\`\`\n\n${words(20, i)}.`,
    (i) => `## Part ${i}\n\n| what | value |\n|---|---|\n| ${words(2, i)} | ${i} |\n| ${words(2, i + 1)} | ${i + 1} |\n\n${words(25, i)}.`,
  ];
  for (let i = 0, shown = 0; shown < n; i++, shown += 5) {
    say("user", `Question ${i}: ${words(14, i)}?`);
    say("assistant", [{ type: "text", text: bodies[i % 3](i) }]);
    for (const k of ["a", "b"]) {
      say("assistant", [{ type: "tool_use", id: `t${i}${k}`, name: "Bash", input: { command: `check ${i}`, description: words(5, i) } }]);
      say("user", [{ type: "tool_result", tool_use_id: `t${i}${k}`, content: words(40, i) }]);
    }
    say("assistant", [{ type: "text", text: bodies[(i + 1) % 3](i + 1) }]);
    say("assistant", [{ type: "text", text: `${words(35, i)}.` }]);
  }
  return out;
}

/** Page-side: the stand-in's transcript takes what is sent, and what the UI thread does is noted. */
const inPage = ({ lines, lag }) => {
  localStorage.setItem("deck.selectedPane", "deck-server/try|w1:p2");
  window.__deckTranscript = lines;
  const write = (o) => { lines.push(JSON.stringify({ timestamp: new Date().toISOString(), ...o })); window.__deckEmit("deck://transcript", { session_id: "fake-session", len: lines.length }); };
  const sent = window.__deckSent = [];
  sent.push = (m) => {
    // Written a moment after the node took it; its answer once that was streamed.
    setTimeout(() => write({ type: "user", uuid: m.uuid, message: { content: m.text } }), lag + 200);
    setTimeout(() => write({ type: "assistant", uuid: `r-${m.uuid}`, message: { id: `r-${m.uuid}`, content: [{ type: "text", text: "Here is a streamed answer to your message, word by word, the way the headless session writes it." }] } }), lag + 1600);
    return Array.prototype.push.call(sent, m);
  };
  const seen = window.__seen = { tasks: [], events: [], enter: 0, shown: 0, confirmed: 0 };
  new PerformanceObserver((l) => { for (const e of l.getEntries()) seen.tasks.push([e.startTime, e.duration]); }).observe({ type: "longtask" });
  new PerformanceObserver((l) => { for (const e of l.getEntries()) seen.events.push([e.startTime, e.duration, e.name]); }).observe({ type: "event", durationThreshold: 16 });
  window.__begin = () => {
    Object.assign(seen, { tasks: [], events: [], enter: 0, shown: 0, confirmed: 0 });
    const log = document.querySelector(".chat-log");
    const key = (e) => { if (e.key === "Enter") { seen.enter = e.timeStamp; performance.mark("send-enter"); removeEventListener("keydown", key, true); } };
    addEventListener("keydown", key, true);
    const look = new MutationObserver(() => {
      const m = log.querySelector(".msg.user.pending");
      if (m && !seen.shown) { seen.shown = -1; requestAnimationFrame(() => setTimeout(() => { seen.shown = performance.now(); })); }
      if (seen.shown && !seen.confirmed && !log.querySelector(".msg.user.pending.sending")) { seen.confirmed = performance.now(); look.disconnect(); }
    });
    look.observe(log, { childList: true, subtree: true, attributes: true, attributeFilter: ["class"] });
  };
};

const KIND = [
  ["script", /^(FunctionCall|EvaluateScript|TimerFire|FireAnimationFrame|EventDispatch|RunMicrotasks|MajorGC|MinorGC|V8\.GC.*)$/],
  ["style", /^(UpdateLayoutTree|RecalculateStyles|ParseHTML)$/], ["layout", /^Layout$/],
  ["paint", /^(PrePaint|Paint|Layerize|Commit|UpdateLayer|UpdateLayerTree|HitTest|IntersectionObserverController::computeIntersections)$/],
];
/** The main thread's time by kind since Enter; each event without those inside it. */
function split(events) {
  const mark = events.find((e) => e.name === "send-enter");
  const out = { script: 0, style: 0, layout: 0, paint: 0 };
  if (!mark) return out;
  const open = [];
  const mine = events.filter((e) => e.ph === "X" && e.pid === mark.pid && e.tid === mark.tid && e.ts >= mark.ts).sort((a, b) => a.ts - b.ts || b.dur - a.dur);
  for (const e of mine) {
    const kind = KIND.find(([, re]) => re.test(e.name))?.[0];
    if (!kind) continue;
    while (open.length && open.at(-1).end <= e.ts) open.pop();
    if (open.length) out[open.at(-1).kind] -= e.dur / 1000;
    out[kind] += e.dur / 1000;
    open.push({ kind, end: e.ts + e.dur });
  }
  return out;
}

const browser = await chromium.launch({ executablePath: opt("chrome", process.env.CHROME_PATH || "/usr/bin/google-chrome"), headless: true, ignoreDefaultArgs: ["--hide-scrollbars"], args: ["--no-sandbox", "--no-first-run", "--disable-background-networking"] });
const mid = (l) => [...l].sort((a, b) => a - b)[Math.floor((l.length - 1) / 2)];
let bad = 0;
const wrong = (what) => { bad++; console.log(`FAIL ${what}`); };

for (const n of list("messages", "20,850")) for (const lag of list("lag", "0,1500")) {
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  page.on("pageerror", (e) => wrong(`page error: ${e.message}`));
  await page.addInitScript(inPage, { lines: conversation(n), lag });
  const cdp = await page.context().newCDPSession(page);
  await page.goto(`${url}/?sendlag=${lag}`);
  const input = page.locator(".chat-row textarea");
  await page.locator(".chat-menu.ask").first().waitFor({ timeout: 60_000 });
  // The stand-in's Claude begins with a question: stopped, the chat is at rest.
  await input.press("Escape"); await page.waitForTimeout(800);
  if (await page.locator(".chat-edit").count()) { await input.press("Escape"); await page.waitForTimeout(500); }
  if (Number(opt("cpu", "1")) > 1) await cdp.send("Emulation.setCPUThrottlingRate", { rate: Number(opt("cpu")) });
  const there = await page.locator(".chat-log .msg").count();
  const rows = [];
  for (let i = 0; i < runs; i++) {
    const text = `message number ${i} of this run`;
    await input.fill(text); await page.waitForTimeout(300);
    const events = [];
    const take = (e) => events.push(...e.value);
    cdp.on("Tracing.dataCollected", take);
    await cdp.send("Tracing.start", { transferMode: "ReportEvents", traceConfig: { includedCategories: ["devtools.timeline", "blink.user_timing", "disabled-by-default-devtools.timeline"], excludedCategories: ["*"] } });
    if (profile) { await cdp.send("Profiler.enable"); await cdp.send("Profiler.setSamplingInterval", { interval: 200 }); await cdp.send("Profiler.start"); }
    await page.evaluate(() => window.__begin());
    await page.mouse.move(600, 400);
    await input.press("Enter");
    // Typed on, and scrolled up and back down, while it is on its way.
    for (const c of "typed on") await page.keyboard.type(c, { delay: 20 });
    const top = await page.locator(".chat-log").evaluate((l) => l.scrollTop);
    await page.mouse.wheel(0, -400); await page.waitForTimeout(200);
    const up = await page.locator(".chat-log").evaluate((l) => l.scrollTop);
    if (n > 20 && up >= top) wrong(`${n}/${lag}: the wheel did not move the chat (${top} -> ${up})`);
    await page.mouse.wheel(0, 100_000);
    await page.waitForFunction((want) => [...document.querySelectorAll(".chat-log .msg.user:not(.pending)")].at(-1)?.innerText.includes(want), text, { timeout: 60_000 });
    await page.waitForTimeout(2200); // the answer, and the turn's end
    if (profile) {
      const { profile: got } = await cdp.send("Profiler.stop");
      mkdirSync(profile, { recursive: true });
      writeFileSync(join(profile, `${n}-${lag}.cpuprofile`), JSON.stringify(got));
      const own = new Map(), node = new Map(got.nodes.map((x) => [x.id, x.callFrame]));
      got.samples.forEach((id, k) => { const f = node.get(id), name = `${f.functionName || "(anonymous)"}:${f.lineNumber + 1}`; own.set(name, (own.get(name) ?? 0) + got.timeDeltas[k] / 1000); });
      for (const [name, ms] of [...own].sort((a, b) => b[1] - a[1]).slice(0, 25)) console.log(`   ${ms.toFixed(0).padStart(6)} ms  ${name}`);
    }
    const ended = new Promise((r) => cdp.once("Tracing.tracingComplete", r));
    await cdp.send("Tracing.end"); await ended;
    cdp.off("Tracing.dataCollected", take);
    const s = await page.evaluate(() => window.__seen);
    const after = (l) => l.filter(([start, ms]) => start + ms > s.enter);
    const tasks = after(s.tasks).map(([, ms]) => ms);
    rows.push({ block: Math.max(0, ...tasks), busy: tasks.reduce((a, b) => a + b, 0), shown: s.shown - s.enter, input: Math.max(0, ...after(s.events).map(([, ms]) => ms)), confirmed: s.confirmed - s.enter, ...split(events) });
    const copies = await page.locator(".chat-log .msg.user").filter({ hasText: text }).count();
    if (copies !== 1) wrong(`${n}/${lag}: ${copies} copies of the message`);
    if (await input.inputValue() !== "typed on") wrong(`${n}/${lag}: typed "typed on", there is "${await input.inputValue()}"`);
  }
  // Read further up, words marked, while one more is on its way and is answered: neither moves.
  if (n > 20) {
    await input.fill("sent while reading"); await input.press("Enter");
    await page.mouse.wheel(0, -3000); await page.waitForTimeout(300);
    const place = () => page.evaluate(() => { const m = window.__reading; return { top: Math.round(m.getBoundingClientRect().top), there: m.isConnected, marked: String(getSelection()) }; });
    await page.evaluate(() => {
      const log = document.querySelector(".chat-log").getBoundingClientRect();
      const m = window.__reading = [...document.querySelectorAll(".chat-log .mdtext p")].find((x) => x.getBoundingClientRect().top > log.top + 100);
      getSelection().selectAllChildren(m);
    });
    const before = await place();
    await page.waitForFunction(() => window.__deckTranscript.at(-1).includes("streamed answer") && [...document.querySelectorAll(".chat-log .msg.user:not(.pending)")].at(-1)?.innerText.includes("sent while reading"), null, { timeout: 60_000 });
    await page.waitForTimeout(2200);
    const now = await place();
    if (!before.marked || JSON.stringify(before) !== JSON.stringify(now)) wrong(`${n}/${lag}: read and marked ${JSON.stringify(before)}, then ${JSON.stringify(now)}`);
  }
  console.log(`${there} messages, lag ${lag}, ${runs} runs (median / max)  ${Object.keys(rows[0]).map((k) => `${k} ${Math.round(mid(rows.map((r) => r[k])))}/${Math.round(Math.max(...rows.map((r) => r[k])))}`).join("  ")}`);
  await page.close();
}
await browser.close(); server.close();
process.exit(bad ? 1 : 0);
