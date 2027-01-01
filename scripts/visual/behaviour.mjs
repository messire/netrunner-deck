#!/usr/bin/env node
/**
 * Dialog behaviour in the running app (the browser stand-in, as capture.mjs drives it).
 *
 *   node scripts/visual/behaviour.mjs --url http://localhost:PORT [--chrome PATH] [--only test,test]
 *
 * The unit tests run without a DOM; this opens real dialogs and checks what a person does
 * with them: Esc closes, one Enter is one action, a busy dialog holds Esc and the backdrop,
 * the backdrop closes on a click or on a press as the dialog says, the keyboard starts in
 * the first field, the window's keydown listeners are back to where they were once a
 * dialog closes (counted by an init script that wraps window.addEventListener /
 * removeEventListener), an input method's Enter and Esc are left to it, and an armed
 * confirm disarms when the focus leaves it. Theme and lexicon switches keep the UI in place; a
 * theme switch with a terminal streaming output keeps its xterm instances, buffer and selection
 * and starts no read, subscription or command of its own (the stand-in counts them:
 * `window.__deckCalls`, src/tauri.ts).
 * The tab strip (#105) runs in real time with the browser's own ResizeObserver.
 * Prints one line per check and exits 1 if any failed, 2 if --only names an unknown test or nothing was checked.
 */
import { FIXED_TIME } from "./scenarios.mjs";
import { PageErrors, launchChrome, loadScenario, newScenarioPage, settle, warmUp } from "./standin.mjs";

const args = process.argv.slice(2);
const opt = (name, dflt) => { const i = args.indexOf(`--${name}`); return i >= 0 ? args[i + 1] : dflt; };
const url = (opt("url") ?? "").replace(/\/$/, "");
if (!url) { console.error("usage: node behaviour.mjs --url http://localhost:PORT [--chrome /usr/bin/google-chrome]"); process.exit(2); }
const chrome = opt("chrome", process.env.CHROME_PATH || "/usr/bin/google-chrome");
// --only name,name: run only these tests (by the name given to `run`).
const only = opt("only") ? new Set(opt("only").split(",")) : null;

const CHAT = { "deck.selectedPane": "deck-server/try|w1:p2" };
const TERM = { "deck.selectedPane": "herdr|w1:p1" };

/** Page-side: counts the window's live keydown listeners (a listener and its capture flag are one). */
const countKeyListeners = () => {
  const live = new Map();
  const capture = (o) => (typeof o === "boolean" ? o : !!o?.capture);
  const add = window.addEventListener.bind(window), remove = window.removeEventListener.bind(window);
  window.addEventListener = (type, l, o) => {
    if (type === "keydown" && l) { const caps = live.get(l) ?? new Set(); caps.add(capture(o)); live.set(l, caps); }
    return add(type, l, o);
  };
  window.removeEventListener = (type, l, o) => {
    if (type === "keydown" && l) { const caps = live.get(l); caps?.delete(capture(o)); if (caps && !caps.size) live.delete(l); }
    return remove(type, l, o);
  };
  window.__keydownListeners = () => [...live.values()].reduce((n, c) => n + c.size, 0);
};

const results = [], known = new Set();
const emit = ({ name, ok, detail }) => { results.push({ name, ok }); console.log(`${ok ? "ok  " : "FAIL"} ${name}${!ok && detail ? `  (${detail})` : ""}`); };
// A test's checks are held until its attempt counts (see run).
let held = null;
const check = (name, ok, detail = "") => { const r = { name, ok, detail }; if (held) held.push(r); else emit(r); };

const browser = await launchChrome(chrome);
await warmUp(browser, url);

const lookers = (page) => ({
  /** Elements that match and are not the dead copy of a closed one (Reveal leaves it inert while it fades). */
  live: (sel) => page.locator(sel).evaluateAll((els) => els.filter((e) => !e.closest("[inert]")).length),
  focusedIn: (sel) => page.evaluate((s) => !!document.activeElement?.closest(s), sel),
});

/**
 * One fresh page per test, loaded like a capture scenario, with the listener counter. An attempt
 * whose load had page errors, or under which Vite re-optimised its dependencies, does not count:
 * its checks are dropped and the test runs again from scratch (up to 3 times; the last one counts).
 */
async function run(name, sc, body) {
  known.add(name);
  if (only && !only.has(name)) return;
  for (let attempt = 1; attempt <= 3; attempt++) {
    held = [];
    const again = await runOnce(name, sc, body, attempt === 3);
    const checks = held;
    held = null;
    if (!again) { checks.forEach(emit); return; }
    console.log(`retry ${name} (attempt ${attempt + 1})`);
  }
}

/** True when the attempt should be run again (and `last` is not set). */
async function runOnce(name, sc, body, last) {
  const { context, page, ctx, errors } = await newScenarioPage(browser, 1, sc.size);
  const flake = () => !last && errors.some((e) => e.includes("[vite] optimized dependencies changed"));
  try {
    await loadScenario(page, ctx, { name, init: countKeyListeners, ...sc }, { url, fixedTime: FIXED_TIME });
    const t = {
      page,
      settle: (ms = 600) => settle(page, ctx, ms),
      ...lookers(page),
      keys: () => page.evaluate(() => window.__keydownListeners()),
      active: () => page.evaluate(() => { const a = document.activeElement; return { tag: a?.tagName ?? "", text: (a?.textContent ?? "").trim(), cls: a?.className ?? "", sel: a && "selectionStart" in a ? [a.selectionStart, a.selectionEnd, a.value.length] : null }; }),
      /** A press on the veil, outside the box: the top left corner of the window. */
      veil: { x: 6, y: 6 },
    };
    await body(t);
    if (flake()) return true;
    if (errors.length) check(`${name}: no page errors`, false, errors.join(" | "));
  } catch (e) {
    if (flake() || (!last && e instanceof PageErrors)) return true;
    check(`${name}: ran`, false, String(e.message ?? e).split("\n")[0]);
  } finally {
    await context.close();
  }
  return false;
}

/** One test in real time, on a page without the stand-in's fake clock and observers. */
async function runReal(name, sc, body) {
  known.add(name);
  if (only && !only.has(name)) return;
  const { context, page, errors } = await newScenarioPage(browser, 1);
  try {
    await page.addInitScript((kv) => { for (const [k, v] of Object.entries(kv)) localStorage.setItem(k, v); }, sc.storage);
    await page.addInitScript(sc.init);
    await page.goto(`${url}/${sc.query}`, { waitUntil: "load" });
    await page.waitForTimeout(2500);
    await body({ page, wait: (ms) => page.waitForTimeout(ms), ...lookers(page) });
    if (errors.length) check(`${name}: no page errors`, false, errors.join(" | "));
  } catch (e) {
    check(`${name}: ran`, false, String(e.message ?? e).split("\n")[0]);
  } finally {
    await context.close();
  }
}

// NEW TAB: window keys, keyStop all, click on the backdrop, focus now.
await run("new-tab", { storage: TERM }, async (t) => {
  const box = ".dlgbox.newtab";
  const keys0 = await t.keys();
  const tabs = () => t.live(".tabs .tab:not(.add)");
  const tabs0 = await tabs();
  await t.page.click(".tabs .tab.add"); await t.settle();
  check("new tab: opens", (await t.live(box)) === 1);
  check("new tab: the keyboard starts in its field", await t.focusedIn(`${box} input.arc-q`));
  check("new tab: its keydown listener and the one that holds the focus are added", (await t.keys()) === keys0 + 2, `${keys0} → ${await t.keys()}`);
  // An input method's Enter and Esc are its own.
  await t.page.evaluate(() => { for (const key of ["Enter", "Escape"]) document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key, isComposing: true, bubbles: true, cancelable: true })); });
  await t.settle();
  check("new tab: Enter and Esc of a composing IME do nothing", (await t.live(box)) === 1 && (await tabs()) === tabs0);
  await t.page.keyboard.press("Enter"); await t.settle(1500);
  check("new tab: one Enter opens one tab and closes the dialog", (await tabs()) === tabs0 + 1 && (await t.live(box)) === 0, `tabs ${tabs0} → ${await tabs()}`);
  check("new tab: the listener is gone after Enter closed it", (await t.keys()) === keys0, `${keys0} → ${await t.keys()}`);
  await t.page.keyboard.press("Enter"); await t.settle(1500);
  check("new tab: an Enter after closing does nothing more", (await tabs()) === tabs0 + 1);

  await t.page.click(".tabs .tab.add"); await t.settle();
  const before = await tabs();
  await t.page.locator(`${box} .dlga .ui-btn`).first().focus(); await t.page.keyboard.press("Enter"); await t.settle(1500);
  check("new tab: Enter on CANCEL cancels", (await t.live(box)) === 0 && (await tabs()) === before);
  await t.page.click(".tabs .tab.add"); await t.settle();
  await t.page.keyboard.press("Escape"); await t.settle();
  check("new tab: Esc closes", (await t.live(box)) === 0);
  check("new tab: the listener is gone after Esc", (await t.keys()) === keys0);

  await t.page.click(".tabs .tab.add"); await t.settle();
  await t.page.mouse.move(t.veil.x, t.veil.y); await t.page.mouse.down(); await t.settle(100);
  check("new tab (click): a press alone on the backdrop does not close", (await t.live(box)) === 1);
  await t.page.mouse.up(); await t.settle();
  check("new tab (click): a click on the backdrop closes", (await t.live(box)) === 0);
  await t.page.click(".tabs .tab.add"); await t.settle();
  await t.page.click(`${box} input.arc-q`); await t.settle(100);
  check("new tab (click): a click inside the box does not close", (await t.live(box)) === 1);
  await t.page.keyboard.press("Escape"); await t.settle();
  // Held Enter on "+" (stock Herdr asks first): the repeats must not confirm the question they opened.
  const enter = async (times) => { for (let i = 0; i < times; i++) { await t.page.keyboard.down("Enter"); await t.settle(100); } };
  await t.page.focus(".tabs .tab.add");
  await enter(6);
  check("new tab: a held Enter on + opens the dialog and does not confirm it", (await t.live(box)) === 1 && (await tabs()) === tabs0 + 1, `dialogs ${await t.live(box)}, tabs ${tabs0 + 1} → ${await tabs()}`);
  await t.page.keyboard.up("Enter");
  await t.page.keyboard.press("Escape"); await t.settle();
  check("new tab: Esc gives the focus back to the + that opened it", (await t.live(box)) === 0 && await t.focusedIn(".tabs .tab.add"));
  await enter(1); await t.page.keyboard.up("Enter");
  await enter(6); await t.page.keyboard.up("Enter"); await t.settle(1500);
  check("new tab: the next press of Enter confirms, once", (await t.live(box)) === 0 && (await tabs()) === tabs0 + 2, `tabs ${tabs0 + 1} → ${await tabs()}`);
  check("new tab: listeners back to the start after all openings", (await t.keys()) === keys0, `${keys0} → ${await t.keys()}`);
});

// NEW CONSTRUCT: a text area without an Enter of its own, so a held Enter goes on writing newlines.
await run("held-newline", { storage: TERM, query: "?constructs" }, async (t) => {
  const area = ".dlgbox .ct-wish";
  await t.page.click('.dock-tab[data-tab="constructs"]'); await t.settle();
  await t.page.locator('.dock-foot button:has-text("NEW")').last().click(); await t.settle();
  await t.page.keyboard.type("a");
  for (let i = 0; i < 4; i++) await t.page.keyboard.down("Enter");
  await t.page.keyboard.up("Enter"); await t.settle();
  const text = await t.page.inputValue(area);
  check("text area in a dialog: a held Enter writes a newline per repeat", text === "a\n\n\n\n", JSON.stringify(text));
});

// DECISIONS (#121): an answer is for what was read, goes out once, and never to a neighbour.
const DOCK = { ...TERM, "deck.dock": '{"open":"constructs","pinned":{"constructs":true}}' };
const LIFE = { storage: DOCK, query: "?constructs=life" };
const H7 = '[data-decision="vps|bot-atlas|H-7"]', DBOX = ".dc-box", ALLOW = `${DBOX} .dlga .ui-btn:last-child`;
const decisionsOpen = async (t) => { await t.page.click(".ct-views [role=radio]:nth-child(2)"); await t.settle(); };
const answers = (t) => t.page.evaluate(() => window.__deckAnswers ?? []);
const elsewhere = async (t, change) => { await t.page.evaluate((c) => window.__deckHolds("vps", "bot-atlas", "H-7", c), change); await t.settle(3000); };

await run("decision-keyboard", LIFE, async (t) => {
  const keys0 = await t.keys();
  await t.page.focus(".ct-views [aria-checked=true]");
  await t.page.keyboard.press("ArrowRight"); await t.page.keyboard.press("Tab"); await t.settle();
  check("decisions: the arrow opens them, Tab goes to the most urgent", await t.focusedIn(H7));
  await t.page.keyboard.press("Enter"); await t.settle();
  check("decision: Enter opens it and starts at the call, not on a button", (await t.live(DBOX)) === 1 && await t.focusedIn(".dc-call"));
  await t.page.keyboard.press("Enter"); await t.settle();
  check("decision: a second Enter answers nothing", (await answers(t)).length === 0 && (await t.live(DBOX)) === 1);
  for (let i = 0; i < 12 && !await t.focusedIn(ALLOW); i++) await t.page.keyboard.press("Tab");
  check("decision: Tab reaches ALLOW ONCE", await t.focusedIn(ALLOW));
  await t.page.keyboard.press("Enter"); await t.settle(3000);
  const a = await answers(t);
  check("decision: the answer names node, bot, question, seq and version", a.length === 1 && JSON.stringify(a[0]) === JSON.stringify({ node: "vps", id: "bot-atlas", hold: "H-7", seq: 3, version: 1, answer: "allow_once" }), JSON.stringify(a));
  check("decision: answered it closes, and its row says so", (await t.live(DBOX)) === 0 && (await t.live(`${H7}.over`)) === 1);
  check("decision: listeners back to the start", (await t.keys()) === keys0, `${keys0} → ${await t.keys()}`);
});

await run("decision-double", LIFE, async (t) => {
  await decisionsOpen(t);
  await t.page.dblclick(H7); await t.settle();
  check("decision: a double click on its row opens it and answers nothing", (await t.live(DBOX)) === 1 && (await answers(t)).length === 0);
  await t.page.dblclick(ALLOW); await t.settle(3000);
  check("decision: a double click on ALLOW ONCE is one answer", (await answers(t)).length === 1, JSON.stringify(await answers(t)));
});

await run("decision-changed", LIFE, async (t) => {
  await decisionsOpen(t);
  await t.page.click(H7); await t.settle();
  const before = await t.page.textContent(".dc-call"), words = ".dc-words textarea";
  await t.page.fill(words, "ask ann first"); await t.settle();
  await elsewhere(t, { call: { command: "rm -rf /srv" } });
  const locked = await t.page.locator(`${DBOX} .dlga .ui-btn:not(:first-of-type)`).evaluateAll((b) => b.every((x) => x.disabled));
  check("decision: changed under the reader it still shows what was read, says so and takes no answer", (await t.page.textContent(".dc-call")) === before && locked && (await t.live(`${DBOX} [role=alert]`)) === 1);
  await t.page.click(`${DBOX} .ct-body .ui-notice.t-warning .ui-btn`); await t.settle();
  check("decision: read again the words written are still there, and nothing went out", await t.page.inputValue(words) === "ask ann first" && (await answers(t)).length === 0);
  await t.page.fill(words, ""); await t.settle();
  check("decision: read again it shows the new call and can be answered", (await t.page.textContent(".dc-call")) === "rm -rf /srv" && await t.page.locator(ALLOW).isEnabled() && (await answers(t)).length === 0);
  await elsewhere(t, { state: "declined" });
  check("decision: answered elsewhere, it is locked", (await t.live(`${DBOX} [role=alert]`)) === 1 && !await t.page.locator(ALLOW).isEnabled());
  await t.page.keyboard.press("Escape"); await t.settle();
  check("decision: and its row says so", (await t.live(`${H7}.over`)) === 1);
});

await run("decision-words", LIFE, async (t) => {
  await decisionsOpen(t);
  await t.page.click(H7); await t.settle();
  await t.page.fill(".dc-words textarea", "ask ann first"); await t.settle();
  check("decision: with words written it cannot be allowed by mistake", !await t.page.locator(ALLOW).isEnabled());
  await t.page.click(`${DBOX} .dlga .ui-btn:nth-of-type(3)`); await t.settle(3000);
  const a = await answers(t);
  check("decision: DECLINE takes the words along", a.length === 1 && a[0].answer === "decline" && a[0].text === "ask ann first", JSON.stringify(a));
});

await run("decision-lost", { ...LIFE, query: "?constructs=life,down" }, async (t) => {
  await t.settle(3000); await decisionsOpen(t);
  check("decisions: those of a node without contact are marked", (await t.live(`${H7}.is-lost`)) === 1);
  await t.page.click(H7); await t.settle();
  check("decision: and take no answer", (await t.live(DBOX)) === 1 && !await t.page.locator(ALLOW).isEnabled());
});

// #106: a menu is for the bot it was opened on, whatever the list does meanwhile.
await run("bot-menu", { storage: DOCK, query: "?constructs=equal" }, async (t) => {
  const states = () => t.page.evaluate(() => Object.fromEntries(Object.entries(window.__deckBots).map(([n, l]) => [n, l.map((b) => `${b.id}:${b.state}`)])));
  const [target] = await t.page.evaluate(() => window.__deckBots.vps.filter((b) => b.state === "active").map((b) => b.id));
  const row = ".menu .menu-item";
  await t.page.click(`[data-bot="vps|${target}"]`, { button: "right" }); await t.settle();
  // Its neighbours go: the cards move up under the open menu.
  await t.page.evaluate((id) => { const l = window.__deckBots.vps; for (let i = l.length; i--;) if (l[i].id !== id) l.splice(i, 1); window.__deckBots.local.splice(0, 2); }, target);
  const before = await states();
  await t.settle(3000);
  const items = await t.page.locator(row).allTextContents();
  await t.page.locator(row).filter({ hasText: /^STOP/ }).first().click(); await t.settle(3000);
  const after = await states();
  check("bot menu: it acts on the bot it was opened for", after.vps[0] === `${target}:stopped` && JSON.stringify(after.local) === JSON.stringify(before.local), JSON.stringify({ items, before, after }));
  await t.page.click(`[data-bot="vps|${target}"]`, { button: "right" }); await t.settle();
  await t.page.evaluate(() => { window.__deckBots.vps.length = 0; }); await t.settle(3000);
  const left = await states();
  if (await t.live(".menu")) { await t.page.locator(row).first().click(); await t.settle(); }
  check("bot menu: its bot is gone: nothing opens and nobody else is touched", (await t.live(".dlgbox")) === 0 && JSON.stringify(await states()) === JSON.stringify(left));
});

// #239: a bot whose state changes takes its card along, and the focus with it.
await run("bot-focus", { storage: DOCK, query: "?constructs=life" }, async (t) => {
  const card = '[data-bot="vps|bot-1"]', button = `${card} .ct-ops .ui-btn`, more = `${card} .ct-ops .ui-btn:last-child`;
  const group = () => t.page.evaluate((s) => { let el = document.querySelector(s); while (el && !el.matches(".ct-gh")) el = el.previousElementSibling; return el?.dataset.group; }, card);
  const set = (o) => t.page.evaluate((x) => Object.assign(window.__deckBots.vps.find((b) => b.id === "bot-1"), x), o);
  await t.page.focus(button); await t.page.keyboard.press("Enter"); await t.settle(3000);
  check("bot focus: PAUSE by key moves the card, its button keeps the focus", (await group()) === "paused" && await t.focusedIn(button), await group());
  await t.page.click(more); await t.settle();
  await set({ state: "failed", reason: "Connection timeout" }); await t.settle(3000);
  check("bot focus: its state changes under its open menu, which stays", (await group()) === "failed" && (await t.live(".menu")) === 1, await group());
  await t.page.keyboard.press("Escape"); await t.settle();
  check("bot focus: the closed menu leaves the focus on its card", await t.focusedIn(more));
  await t.page.click('.ct-gh[data-group="paused"]'); await t.page.focus(more);
  await set({ state: "paused", desired: "paused", reason: null }); await t.settle(3000);
  check("bot focus: gone into a folded group, the group has the focus", (await t.live(card)) === 0 && await t.focusedIn('.ct-gh[data-group="paused"]'));
  await t.page.click('.ct-gh[data-group="paused"]'); await t.page.click(`${card} .ct-main`); await t.settle();
  await t.page.keyboard.press("Escape"); await t.settle();
  check("bot focus: its closed details give the focus back to the card", await t.focusedIn(`${card} .ct-main`));
  await t.page.keyboard.press("Escape"); await t.settle();
  check("dock: Esc closes the panel, its tab has the focus", (await t.live(".dock-panel")) === 0 && await t.focusedIn('.dock-tab[data-tab="constructs"]'));
  await t.page.keyboard.press("Enter"); await t.settle();
  check("dock: opened again, the chosen card is marked", (await t.live(`${card}.sel`)) === 1);
});

// NOTICES (#238, src/notices.ts): what merges, how long they stay, where they stand, what is read out.
const NOTE = ".notices .ui-note";
const raise = (t, ...list) => t.page.evaluate((l) => l.forEach((e) => window.__deckNotice(e)), list);
const gone = { tone: "danger", source: "pull", text: "no such remote" };
/** Without those that the stand-in's own events raise. */
const cleared = async (t) => { await t.settle(4000); for (let n = await t.live(NOTE); n; n--) { await t.page.locator(".ui-note-x").first().click(); } await t.page.evaluate(() => document.activeElement?.blur()); await t.page.mouse.move(5, 5); await t.settle(200); };
await run("notices", { storage: CHAT }, async (t) => {
  await cleared(t);
  await t.page.evaluate(() => { window.__said = []; new MutationObserver((l) => { for (const m of l) { for (const n of m.addedNodes) window.__said.push(n.textContent); if (m.type === "characterData") window.__said.push("changed"); } }).observe(document.querySelector(".ui-read"), { childList: true, subtree: true, characterData: true }); });
  const cards = () => t.page.locator(NOTE).evaluateAll((l) => l.map((e) => `${e.querySelector(".ui-note-s").textContent}${e.querySelector(".ui-note-n")?.textContent ?? ""}`));
  await raise(t, gone, gone, gone, { ...gone, source: "tab.create" }); await t.settle(200);
  check("notices: equal ones are one card with a count, another source is another card", (await cards()).join() === "tab.create,pull×3", (await cards()).join());
  const said = () => t.page.evaluate(() => window.__said);
  check("notices: each is read out once, a repetition not again", (await said()).join("|") === "pull: no such remote|tab.create: no such remote", (await said()).join("|"));
  await raise(t, { ...gone, source: "c" }, { ...gone, source: "d" }); await t.settle(200);
  check("notices: at most three", (await cards()).join() === "d,c,tab.create", (await cards()).join());
  await t.settle(13_000);
  check("notices: they go by themselves", (await t.live(NOTE)) === 0);

  await raise(t, gone); await t.settle(200); await t.page.hover(NOTE); await t.settle(30_000);
  check("notices: the pointer on one holds it", (await t.live(NOTE)) === 1);
  await t.page.mouse.move(5, 5); await t.settle(13_000);
  check("notices: and it goes once the pointer left", (await t.live(NOTE)) === 0);

  await raise(t, gone, { ...gone, source: "b" }); await t.settle(200);
  await t.page.focus(".chat-input textarea"); await t.page.focus(".ui-note-x"); await t.settle(30_000);
  check("notices: the focus on one holds them", (await t.live(NOTE)) === 2);
  await t.page.keyboard.press("Enter"); await t.settle();
  check("notices: closed with the keyboard, the focus goes to the next", (await cards()).join() === "pull" && await t.focusedIn(".ui-note-x"));
  await t.page.keyboard.press("Enter"); await t.settle();
  check("notices: after the last one it is back where it was", (await t.live(NOTE)) === 0 && await t.focusedIn(".chat-input"));

  await t.page.focus(".chat-input textarea"); await raise(t, gone, { ...gone, source: "b" }, { ...gone, source: "c" }); await t.settle(400);
  await t.page.locator(".ui-note-x").first().click(); await t.settle(400);
  check("notices: closed with the mouse, the focus is back in the composer", (await cards()).join() === "b,pull" && await t.focusedIn(".chat-input"), (await cards()).join());
  await t.page.mouse.move(5, 5); await t.settle(13_000);
  check("... and the others go in their time", (await t.live(NOTE)) === 0);

  const hide = (on) => t.page.evaluate((h) => { Object.defineProperty(document, "hidden", { value: h, configurable: true }); document.dispatchEvent(new Event("visibilitychange")); }, on);
  await hide(true); await raise(t, gone); await t.settle(60_000);
  check("notices: none goes while the window is hidden", (await t.live(NOTE)) === 1);
  await hide(false); await t.settle(11_000);
  check("notices: it has its whole time afterwards", (await t.live(NOTE)) === 1);
  await t.settle(2000);
  check("... and then goes", (await t.live(NOTE)) === 0);
  await t.page.keyboard.press("Control+k"); await t.settle(); await raise(t, gone); await t.settle(20_000);
  const under = !await t.page.locator(NOTE).first().isVisible();
  check("notices: while a surface lies over the page they are out of sight and wait", (await t.live(NOTE)) === 1 && under);
  await t.page.keyboard.press("Escape"); await t.settle(13_000);
  check("... and go after it", (await t.live(NOTE)) === 0);
});
/** The cards in sight (the whole of them), and which of `over` they touch. */
const seen = (t, ...over) => t.page.evaluate((qs) => {
  const b = document.querySelector(".notices").getBoundingClientRect(), all = [...document.querySelectorAll(".notices .ui-note")].map((e) => e.getBoundingClientRect());
  const whole = all.filter((r) => r.left >= b.left && r.right <= b.right && r.top >= b.top && r.bottom <= b.bottom + .5);
  const cut = all.length - whole.length - all.filter((r) => r.right <= b.left).length;
  const hit = qs.filter((q) => [...document.querySelectorAll(q)].some((e) => { const x = e.getBoundingClientRect(); return whole.some((r) => r.left < x.right - 1 && r.right > x.left + 1 && r.top < x.bottom - 1 && r.bottom > x.top + 1); }));
  return { whole: whole.length, cut, hit, newest: whole.includes(all[0]) };
}, over);
const KEEP = [".main .th button", ".chat-menu", ".chat-input", ".titlebar", ".keys", ".dock"];
await run("notices-place", { storage: CHAT, size: { width: 1100, height: 700 } }, async (t) => {
  await cleared(t);
  await t.page.fill(".chat-input textarea", "line\n".repeat(30)); await t.settle();
  const long = `${"слово ".repeat(60)}\n${"hint: once more\n".repeat(30)}`;
  await raise(t, ...["a", "b", "c"].map((source) => ({ ...gone, source, text: "слово ".repeat(20), detail: long, action: undefined }))); await t.settle();
  for (let i = 0; i < 3; i++) await t.page.evaluate((n) => document.querySelectorAll(".ui-note .ui-note-a .ui-btn")[n].click(), i);
  await t.settle();
  const at = await seen(t, ...KEEP);
  check("notices: three unfolded ones cover neither a full composer nor the window's buttons nor the dock, and none is cut", (await t.live(".ui-note-d")) === 3 && at.whole > 0 && !at.cut && !at.hit.length, JSON.stringify(at));
  await t.settle(60_000);
  check("notices: an unfolded one stays", (await t.live(NOTE)) === 3);
});
await run("notices-clear", { storage: CHAT, size: { width: 1100, height: 700 } }, async (t) => {
  await cleared(t);
  const three = () => raise(t, ...["a", "b", "c"].map((source) => ({ ...gone, source, text: "слово ".repeat(12) })));
  await three(); await t.settle(400);
  let at = await seen(t, ...KEEP);
  check("notices: with a question they cover neither it nor the head's buttons, and none is cut", at.whole > 0 && !at.cut && !at.hit.length, JSON.stringify(at));
  // Three of about 130 characters: the newest is the one in sight.
  await cleared(t); await raise(t, ...["a", "b", "c"].map((source) => ({ ...gone, source, text: "the remote refused the branch: it is behind its counterpart by several commits, and a merge needs a decision of yours first, please" }))); await t.settle(400);
  at = await seen(t, ...KEEP);
  check("notices: of three long ones the newest is in sight", at.newest && !at.cut && !at.hit.length, JSON.stringify(at));
  // Of three high ones not all have room: the others wait, and come when it is there.
  await cleared(t); await raise(t, ...["a", "b", "c"].map((source) => ({ ...gone, source, text: "слово ".repeat(24) }))); await t.settle(400);
  const first = await seen(t);
  await t.settle(13_000);
  const then = await seen(t);
  check("notices: one without room waits out of sight and is shown when there is some", first.whole < 3 && !first.cut && then.whole > 0 && first.whole + then.whole === 3, JSON.stringify([first, then]));
  await cleared(t); await three(); await t.settle(400);
  await t.page.evaluate(() => { const q = document.querySelector(".chat-menu"); q.style.minHeight = "900px"; q.scrollIntoView({ block: "start" }); }); await t.settle(400);
  at = await seen(t, ...KEEP);
  check("notices: a question that fills the chat is not covered either", at.whole > 0 && !at.cut && !at.hit.length, JSON.stringify(at));
  for (const n of [2, 3, 4, 5]) {
    await t.page.click(`.titlebar .vtab:nth-of-type(${n})`); await t.settle(600); await three(); await t.settle(400);
    const low = await t.page.evaluate(() => { const r = [...document.querySelectorAll(".notices .ui-note")].map((e) => e.getBoundingClientRect()); return { gap: document.querySelector(".keys").getBoundingClientRect().top - Math.max(...r.map((x) => x.bottom)), right: innerWidth - Math.max(...r.map((x) => x.right)) }; });
    check(`notices: on page ${n} they stand at the lower right, above the key bar`, low.gap >= 0 && low.gap < 24 && low.right < 24, JSON.stringify(low));
  }
});
await run("notices-popup", { storage: CHAT }, async (t) => {
  await cleared(t); await raise(t, gone); await t.settle(400);
  await t.page.locator(".term.chat .th [aria-haspopup=menu]").first().click(); await t.settle(400);
  const hit = await t.page.locator(".mode-pop .slash-it").evaluateAll((l) => l.every((e) => { const r = e.getBoundingClientRect(); return [r.left + 9, r.right - 9].every((x) => e.contains(document.elementFromPoint(x, r.top + r.height / 2))); }));
  await t.settle(20_000);
  check("notices: a list opened in the pane is not under them, and they wait", hit && (await t.live(NOTE)) === 1);
  await t.page.locator(".term.chat .th [aria-haspopup=menu]").first().click(); await t.settle(1000);
  check("... are back when it is closed", await t.page.locator(NOTE).first().isVisible());
  await t.settle(13_000);
  check("... and then go", (await t.live(NOTE)) === 0);
});
// The first card comes into a box without a size: it ages like any other.
await run("notices-first", { storage: TERM }, async (t) => {
  await t.settle(3500);
  const n = await t.live(NOTE);
  await t.settle(13_000);
  check("notices: the first one goes by itself", n > 0 && (await t.live(NOTE)) === 0, `${n} → ${await t.live(NOTE)}`);
});
const countTold = () => { window.__told = 0; window.__deckAnswer = (cmd) => { if (cmd !== "notify") return undefined; window.__told++; return null; }; };
await run("notices-events", { storage: TERM, query: "?constructs=life", init: countTold }, async (t) => {
  const told = () => t.page.evaluate(() => window.__told);
  await t.settle(6000);
  const n = await t.live(NOTE), calls = await told();
  check("notices: what the system is told of stands in the page too, and is told once", n > 0 && calls > 0 && calls <= n, `${n} cards, ${calls} notifications`);
  const open = t.page.locator(`${NOTE} .ui-note-a .ui-btn`).first();
  const source = await t.page.locator(".ui-note-s").first().innerText();
  await open.click(); await t.settle();
  check("notices: its action goes there, and takes the card along", !(await t.page.locator(".ui-note-s").allTextContents()).includes(source) && (await told()) === calls, source);
});
// Two runs whose closing fails in the same way: a card each, with the run's name.
await run("notices-named", { storage: TERM, init: () => { window.__deckAnswer = (cmd, a) => (JSON.stringify(a ?? {}).includes("pane.close") ? Promise.reject(new Error("link down")) : undefined); } }, async (t) => {
  await cleared(t);
  for (const n of ["Codex", "pwsh", "pwsh"]) { await t.page.locator(`.side .ss:has(.nm:text-is("${n}"))`).first().click({ button: "right" }); await t.settle(); for (let i = 0; i < 2; i++) { await t.page.locator(".menu .menu-item").last().click(); await t.settle(600); } }
  const l = await t.page.locator(NOTE).evaluateAll((e) => e.map((x) => [x.querySelector(".ui-note-s").textContent, x.querySelector(".ui-note-n")?.textContent ?? "", x.querySelector(".ui-note-t").textContent]));
  check("notices: the same failure of two runs is two cards, each with its run; the same run's is counted", l.length === 2 && l[0][0] !== l[1][0] && l[0][1] === "×2" && !l[1][1] && l.every((x) => x[0] && !x[0].includes("pane.close") && x[2] === "pane.close: link down"), JSON.stringify(l));
});
// A dialog that destroys (#238): the keyboard starts on the way out, and the focus goes back.
await run("alert", { query: "?constructs=life", storage: { "deck.dock": '{"open":"constructs","pinned":{"constructs":true}}' } }, async (t) => {
  const box = ".dlgbox.t-danger", bot = '[data-bot="vps|bot-atlas"]';
  const there = () => t.page.evaluate(() => window.__deckBots.vps.some((b) => b.id === "bot-atlas"));
  const open = async () => { await t.page.click(bot, { button: "right" }); await t.settle(); await t.page.locator(".menu .menu-item").last().click(); await t.settle(1500); };
  await open();
  check("alert: opens as an alert dialog with a name", (await t.live(`${box}[role=alertdialog][aria-modal=true]`)) === 1);
  check("alert: the keyboard starts on CANCEL", (await t.active()).text.includes("CANCEL"), (await t.active()).text);
  await t.page.keyboard.press("Tab");
  check("alert: Tab goes to the action", (await t.active()).text.includes("DELETE"), (await t.active()).text);
  await t.page.keyboard.press("Tab");
  check("alert: Tab stays in the dialog", await t.focusedIn(box));
  await t.page.keyboard.press("Enter"); await t.settle(1500);
  check("alert: Enter on CANCEL closes and deletes nothing", (await t.live(box)) === 0 && await there());
  await open(); await t.page.keyboard.press("Escape"); await t.settle(1500);
  check("alert: Esc too", (await t.live(box)) === 0 && await there());
});

// RENAME (PromptBox): box keys, focus with the text selected, Enter submits once.
await run("rename", { storage: TERM }, async (t) => {
  const keys0 = await t.keys();
  const open = async (name = "tests") => { await t.page.click(`.side .ss:has(.nm:text-is("${name}"))`, { button: "right" }); await t.settle(); await t.page.click('.menu >> text="RENAME"'); await t.settle(); };
  await open();
  check("rename: opens", (await t.live(".veil .dlgbox")) === 1);
  const a = await t.active();
  check("rename: the keyboard starts in its field, the name selected", a.tag === "INPUT" && !!a.sel && a.sel[0] === 0 && a.sel[1] === a.sel[2] && a.sel[2] > 0, JSON.stringify(a.sel));
  check("rename: one window listener, the one that holds the focus", (await t.keys()) === keys0 + 1);
  await t.page.keyboard.type("renamed"); await t.page.keyboard.press("Enter"); await t.settle(1500);
  check("rename: Enter submits and closes", (await t.live(".veil .dlgbox")) === 0);
  await open("renamed");
  await t.page.keyboard.press("Escape"); await t.settle();
  check("rename: Esc closes", (await t.live(".veil .dlgbox")) === 0);
  check("rename: listeners back to the start", (await t.keys()) === keys0);
});

// ADD NODE (over Deck Config): box keys, press on the backdrop, focus on the next tick.
await run("add-node", {}, async (t) => {
  const box = ".dlgbox.addhost";
  await t.page.keyboard.press("Control+,"); await t.settle();
  const keys0 = await t.keys();
  const open = async () => { await t.page.click('.prefs button:has-text("ADD NODE")'); await t.settle(); };
  await open();
  check("add node: opens over Deck Config", (await t.live(box)) === 1 && (await t.live(".prefs")) === 1);
  check("add node: the keyboard starts in USER (after the tick)", await t.focusedIn(`${box} label.hf.user`));
  check("add node: one window listener more, the one that holds the focus", (await t.keys()) === keys0 + 1, `${keys0} → ${await t.keys()}`);
  // A selection dragged out of a field and released on the backdrop does not close it.
  const r = await t.page.locator(`${box} label.hf.user input`).boundingBox();
  await t.page.mouse.move(r.x + 5, r.y + r.height / 2); await t.page.mouse.down();
  await t.page.mouse.move(t.veil.x, t.veil.y, { steps: 4 }); await t.page.mouse.up(); await t.settle();
  check("add node (press): a drag released on the backdrop does not close", (await t.live(box)) === 1);
  await t.page.mouse.move(t.veil.x, t.veil.y); await t.page.mouse.down(); await t.settle(100);
  check("add node (press): a press on the backdrop closes at once", (await t.live(box)) === 0);
  await t.page.mouse.up(); await t.settle();
  check("add node: Deck Config stays open under it", (await t.live(".prefs")) === 1);
  await open();
  await t.page.keyboard.press("Escape"); await t.settle();
  check("add node: Esc closes it, not Deck Config", (await t.live(box)) === 0 && (await t.live(".prefs")) === 1);
  check("add node: listeners back to the start", (await t.keys()) === keys0);
});

// + ADD IDENTITY: busy while the sign-in starts (the stand-in answers only when the clock moves).
await run("add-identity", { storage: CHAT }, async (t) => {
  const box = ".dlgbox.signin-box";
  const keys0 = await t.keys();
  await t.page.locator('.side .ui-region-hd:has-text("IDENTITIES")').first().evaluate((el) => el.scrollIntoView({ block: "start" }));
  await t.settle();
  await t.page.click(".side .tr-btn.repo.cy"); await t.settle();
  check("add identity: opens", (await t.live(box)) === 1);
  check("add identity: the keyboard is on SIGN IN", await t.page.evaluate(() => document.activeElement?.matches(".signin-box .v-primary") ?? false));
  await t.page.click(`${box} button:has-text("SIGN IN")`);
  check("add identity: SIGN IN makes it busy", (await t.live(`${box} button:has-text("STARTING")`)) === 1);
  await t.page.keyboard.press("Escape");
  check("add identity: busy holds off Esc", (await t.live(box)) === 1);
  await t.page.mouse.click(t.veil.x, t.veil.y);
  check("add identity: busy holds off the backdrop", (await t.live(box)) === 1);
  await t.settle(1000);
  check("add identity: the sign-in went on (the code field)", (await t.live(`${box} input.ui-field`)) === 1);
  check("add identity: the keyboard is in the code field", await t.page.evaluate(() => document.activeElement?.matches(".signin-box input") ?? false));
  await t.page.mouse.click(t.veil.x, t.veil.y); await t.settle();
  check("add identity: not busy, the backdrop closes", (await t.live(box)) === 0);
  check("add identity: listeners back to the start", (await t.keys()) === keys0, `${keys0} → ${await t.keys()}`);
});

// IDENTITIES (#179): the accounts belong to the node they were read from. `__late` holds the answers of the far node.
const twoNodes = () => {
  const list = (...emails) => ({ managed: true, signedIn: true, activeAccountNumber: 1, accounts: emails.map((email, i) => ({ number: i + 1, email, alias: email.split("@")[0].toUpperCase(), active: i === 0 })) });
  window.__late = []; window.__switched = [];
  window.__deckAnswer = (cmd, a) => {
    if (cmd !== "accounts_call" || !["list", "switch", "remove"].includes(a.method)) return undefined;
    const far = a.server.includes("build-box");
    if (a.method !== "list") window.__switched.push([a.method, far ? "far" : "near", a.params.number]);
    if (a.method === "switch") return new Promise((ok) => window.__late.push(() => ok(list("bob@example.com", "ann@example.com"))));
    return far ? new Promise((ok, no) => window.__late.push((fail) => (fail ? no(new Error("no answer within 20s")) : ok(list("eve@example.com", "dan@example.com"))))) : list("ann@example.com", "bob@example.com");
  };
};
await run("accounts-of-node", { storage: CHAT, query: "?xfer=1", init: twoNodes }, async (t) => {
  const names = async () => (await t.page.locator(".side .bio .acc").allTextContents()).join();
  const answer = async (fail = false) => { await t.page.evaluate((f) => window.__late.splice(0).forEach((x) => x(f)), fail); await t.settle(); };
  const goTo = async (n) => { await t.page.keyboard.press(`Alt+${n}`); await t.settle(); };
  await answer();
  check("identities: the near node's", (await names()) === "ANN,BOB", await names());
  await t.page.locator('.side .bio:has-text("BOB")').click({ button: "right" }); await t.settle();
  await goTo(3);
  check("identities: another node is asked: none of the first one's are there", (await names()) === "", await names());
  if (await t.live(".menu")) { await t.page.locator(".menu .menu-item").first().click(); await t.settle(); }
  const to = await t.page.evaluate(() => window.__switched);
  check("identities: a menu that was open acts on its own node", JSON.stringify(to) === '[["switch","near",2]]', JSON.stringify(to));
  await answer(true);
  check("identities: it failed, and the first one's late SWITCH came: still none, and the reason", (await names()) === "" && (await t.live('.side .row.micro:has-text("no answer")')) === 1, await names());
  await t.settle(16000); await answer();
  check("identities: its own, once it answers", (await names()) === "EVE,DAN", await names());
  await goTo(2);
  check("identities: back on the first", (await names()) === "ANN,BOB", await names());
});

// IDENTITIES stands in the order of AUTO-SWITCH → ORDER (#254), without DECK CONFIG having been opened.
const threeIdentities = () => {
  const people = ["anna", "boris", "clara"].map((n, i) => ({ number: i + 1, email: `${n}@example.com`, alias: n.toUpperCase(), active: i === 0, usageStatus: "ok", usage: { fiveHour: { pct: 20 + 25 * i }, sevenDay: { pct: 10 + 20 * i } } }));
  window.__gets = 0; window.__switched = []; window.__refuse = false;
  const kept = () => JSON.parse(sessionStorage.getItem("order") ?? '["anna@example.com","clara@example.com","boris@example.com"]');
  const said = () => ({ enabled: true, order: kept(), excluded: [], configured: true });
  const list = () => ({ managed: true, signedIn: true, activeAccountNumber: people.find((a) => a.active).number, accounts: people.map((a) => ({ ...a })) });
  window.__deckAnswer = (cmd, a) => {
    if (cmd !== "accounts_call") return undefined;
    if (a.method === "list") return list();
    if (a.method === "switch") { window.__switched.push(a.params.number); for (const x of people) x.active = x.number === a.params.number; return list(); }
    if (a.method === "autoswitch.get") { window.__gets++; return said(); }
    if (a.method === "autoswitch.set") { if (window.__refuse) throw new Error("the disk is full"); sessionStorage.setItem("order", JSON.stringify(a.params.order)); return said(); }
    return undefined;
  };
};
await run("identities-order", { storage: CHAT, init: threeIdentities }, async (t) => {
  const cards = () => t.page.evaluate(() => [...document.querySelectorAll(".side .bio")].map((b) => `${b.querySelector(".num").textContent} ${b.querySelector(".acc").textContent}${b.classList.contains("off") ? "" : "*"}`).join());
  const settings = () => t.page.evaluate(() => [...document.querySelectorAll(".prefs .acc-order > *")].map((r) => /ANNA|BORIS|CLARA/.exec(r.textContent)?.[0]).join());
  const is = async (label, want) => check(`identities order: ${label}`, (await cards()) === want, await cards());
  await is("as in ORDER from the start", "01 ANNA*,02 CLARA,03 BORIS");
  check("identities order: asked for once", (await t.page.evaluate(() => window.__gets)) === 1, String(await t.page.evaluate(() => window.__gets)));
  await t.page.locator(".side .bio").nth(2).dblclick(); await t.settle();
  await is("the active one keeps its place", "01 ANNA,02 CLARA,03 BORIS*");
  await t.page.locator(".side .bio").nth(1).dblclick(); await t.settle();
  await is("a double click on the second card switches to it", "01 ANNA,02 CLARA*,03 BORIS");
  check("identities order: by its own number", JSON.stringify(await t.page.evaluate(() => window.__switched)) === "[2,3]");
  await t.page.keyboard.press("Control+,"); await t.settle();
  await t.page.click('.prefs .pnav a:has-text("IDENTITIES")'); await t.settle();
  check("identities order: DECK CONFIG shows the same", (await settings()) === "ANNA,CLARA,BORIS", await settings());
  await t.page.locator('.prefs .acc-order button[aria-label="move up"]').nth(2).click(); await t.settle();
  await is("an arrow moves the card at once", "01 ANNA,02 BORIS,03 CLARA*");
  await t.page.evaluate(() => { window.__refuse = true; });
  await t.page.locator('.prefs .acc-order button[aria-label="move up"]').nth(1).click(); await t.settle();
  await is("a refused one goes back", "01 ANNA,02 BORIS,03 CLARA*");
  check("identities order: and in DECK CONFIG", (await settings()) === "ANNA,BORIS,CLARA", await settings());
  await t.page.reload(); await t.settle(1500);
  await is("kept over a restart", "01 ANNA*,02 BORIS,03 CLARA");
});

// QUICKHACKS (#193): each step starts with an empty filter, and a wizard that was closed stays closed. `__trees` holds the answers with the worktrees.
const heldTrees = () => {
  window.__trees = [];
  const wt = (label, linked) => ({ path: `/work/${label}`, branch: label, label, is_bare: false, is_detached: false, is_prunable: false, is_linked_worktree: linked });
  window.__deckAnswer = (cmd) => (cmd === "quickhack_worktrees" ? new Promise((ok, no) => window.__trees.push((fail) => (fail ? no(new Error("no worktrees today")) : ok({ worktrees: [wt("main", false), wt("feat-search", true)], source: { repo_root: "/work" } })))) : undefined);
};
await run("quickhack-steps", { storage: TERM, query: "?hacks", init: heldTrees }, async (t) => {
  const box = ".dlgbox.wiz, .dlgbox:has(.wiz-list), .dlgbox:has(.wiz-cmd)", FIELD = ".dlgbox .arc-q";
  const answer = async (fail = false) => { await t.page.evaluate((f) => window.__trees.shift()(f), fail); await t.settle(); };
  const enter = async () => { await t.page.keyboard.press("Enter"); await t.settle(); };
  const start = async (name) => { await t.page.click(`.hk-btn:has-text("/${name}")`); await t.settle(); };
  const fresh = async () => (await t.page.locator(FIELD).last().inputValue()) === "" && (await t.live(".wiz-list .hk-empty")) === 0;
  await start("deploy");
  await t.page.keyboard.type("atlas"); await t.settle(); await enter();
  await answer();
  check("quickhack: the worktrees come with an empty filter", await fresh() && (await t.live(".wiz-list > *")) === 2);
  await t.page.keyboard.type("search"); await t.settle();
  check("quickhack: typing filters within a step", (await t.live(".wiz-list > *")) === 1 && (await t.page.locator(FIELD).last().inputValue()) === "search");
  await enter();
  check("quickhack: the next step shows all it has", await fresh());
  await enter();
  check("quickhack: a typed worktree and two Enters lead to the arguments", (await t.live(".dlgbox textarea.arc-q")) === 1);
  await t.page.keyboard.press("Escape"); await t.settle();

  for (const [what, fail] of [["the worktrees", false], ["the error", true]]) {
    await start("deploy"); await enter();
    await t.page.keyboard.press("Escape"); await t.settle();
    await answer(fail);
    check(`quickhack: closed while loading, ${what} open nothing and say nothing`, (await t.live(box)) === 0 && !/no worktrees today/.test(await t.page.locator("body").innerText()));
  }
  await start("deploy"); await enter();
  await t.page.keyboard.press("Escape"); await t.settle();
  await start("hotfix"); await enter();
  await answer();
  check("quickhack: the answer of the first wizard is not the second's", (await t.live(".wiz-list .hk-empty")) === 1 && /hotfix/i.test(await t.page.locator(".dlgbox").last().innerText()));
  await answer();
  await t.page.keyboard.press("2"); await t.settle();
  check("quickhack: a digit picks in the second's own list", (await t.live(".wiz-list > *")) === 1 && /feat-search/.test(await t.page.locator(".dlgbox").last().innerText()));
  await t.page.keyboard.press("Escape"); await t.settle();

  await t.page.click('.dock-foot button:has-text("SLOT")'); await t.settle();
  for (const key of ["1", "2"]) { await t.page.keyboard.press(key); await t.settle(); }
  await t.page.keyboard.type("atl"); await t.settle(); await enter();
  check("quickhack: ADD, too, starts each step with its whole list", await fresh() && /release-notes/.test(await t.page.locator(".wiz-list").last().innerText()));
});

// KEY VAULT (#194, #204): SAVE writes over the file that was read, COPY over the one that was previewed, and no other. `__file` is the .env on the machine
// (null: none), `__target` the one on every other machine, `__written` what was saved or copied; `__old`: the deck-servers know no versions.
const vaultFile = () => {
  window.__file = "TOKEN=one\n"; window.__target = "TOKEN=there\nKEEP=1\n"; window.__written = [];
  let shown;
  window.__deckAnswer = (cmd, a) => {
    if (cmd !== "machine_call" || !a.method.startsWith("deck.secrets.")) return undefined;
    if (window.__unread) return Promise.reject(new Error("no answer within 20s"));
    const name = a.server === (shown ??= a.server) ? "__file" : "__target", path = "/home/me/.claude/.env", now = window[name];
    const version = now === null ? "absent" : `v:${now}`;
    if (a.method === "deck.secrets.read") return { path, exists: now !== null, text: now ?? "", ...(window.__old ? {} : { version }) };
    if (a.method !== "deck.secrets.replace" || window.__old) return Promise.reject(new Error(`the server refused ${a.method}: unknown method ${a.method}`));
    if (a.params.was !== version) return { path, replaced: false };
    window[name] = a.params.text; window.__written.push(a.params.text);
    return { path, replaced: true };
  };
};
await run("vault-save", { storage: CHAT, init: vaultFile }, async (t) => {
  const press = async (name) => { await t.page.click(`.secrets button:has(:text-is("${name}"))`); await t.settle(); };
  const elsewhere = (text) => t.page.evaluate((x) => { window.__file = x; }, text);
  const written = () => t.page.evaluate(() => window.__written.splice(0));
  const type = async (value) => { await t.page.locator(".sec-val input").last().fill(value); await t.settle(); };
  const typed = () => t.page.locator(".sec-val input").last().inputValue();
  const why = async () => (await t.page.locator(".secrets [role=alert]").allTextContents()).join();
  await t.page.keyboard.press("Control+,"); await t.settle();
  await t.page.click('.prefs .pnav a:has-text("KEY VAULT")'); await t.settle();
  await type("two"); await press("SAVE");
  const same = await written();
  check("vault: an unchanged file is saved as before", JSON.stringify(same) === '["TOKEN=two\\n"]' && !await why(), JSON.stringify([same, await why()]));
  for (const [what, now] of [["changed", "TOKEN=two\nOTHER=secret-word\n"], ["deleted", null]]) {
    await type("three"); await elsewhere(now); await press("SAVE");
    const reason = await why(), out = await written();
    check(`vault: a file ${what} meanwhile is not written over; the reason shows, without its values`, out.length === 0 && /nothing was saved/.test(reason) && !/secret-word|two|three/.test(reason), JSON.stringify([out, reason]));
    check(`vault: ... and what was typed is still there (${what})`, (await typed()) === "three");
    await press("RELOAD");
    if (now === null) await press("ADD"); 
  }
  await t.page.locator(".sec-key").last().fill("NEW"); await type("four"); await press("SAVE");
  const made = await written();
  check("vault: a new file is made", JSON.stringify(made) === '["NEW=four\\n"]', JSON.stringify([made, await why()]));
  await elsewhere(null); await press("RELOAD"); await press("ADD");
  await t.page.locator(".sec-key").last().fill("NEW"); await type("five"); await elsewhere("MADE=there\n"); await press("SAVE");
  check("vault: one made there meanwhile is not written over", (await written()).length === 0 && /nothing was saved/.test(await why()));
  await press("RELOAD"); await type("six"); await t.page.evaluate(() => { window.__unread = true; }); await press("SAVE");
  check("vault: no answer: nothing is written, the reason shows", (await written()).length === 0 && /no answer/.test(await why()) && (await typed()) === "six", await why());
  await t.page.evaluate(() => { window.__unread = false; window.__old = true; }); await press("SAVE");
  check("vault: an older deck-server is not written to, and what was typed stays", (await written()).length === 0 && /too old/.test(await why()) && (await typed()) === "six", await why());
});
await run("vault-copy", { storage: CHAT, query: "?xfer=1", init: vaultFile }, async (t) => {
  const written = () => t.page.evaluate(() => window.__written.splice(0));
  const target = (text) => t.page.evaluate((x) => { window.__target = x; }, text);
  const says = async () => (await t.page.locator(".secrets [role=alert]").allTextContents()).join();
  const preview = async () => { await t.page.click('.sec-copy button:has-text("COPY TO")'); await t.settle(); await t.page.click(".sec-menu button >> nth=0"); await t.settle(); };
  const copy = async () => { await t.page.click('.sec-confirm button:has(:text-is("COPY"))'); await t.settle(); };
  await t.page.keyboard.press("Control+,"); await t.settle();
  await t.page.click('.prefs .pnav a:has-text("KEY VAULT")'); await t.settle();
  await preview();
  check("vault: COPY TO says what it would do", /0 new, 1 replaced/.test(await says()), await says());
  await copy();
  const out = await written();
  check("vault: COPY writes what was previewed", JSON.stringify(out) === '["TOKEN=one\\nKEEP=1\\n"]' && !await says(), JSON.stringify([out, await says()]));
  for (const [what, now] of [["changed", "OTHER=secret-word\n"], ["deleted", null]]) {
    await target("TOKEN=there\n"); await preview(); await target(now); await copy();
    const reason = await says();
    check(`vault: a target ${what} after the preview is not written over; the reason shows, without its values`, (await written()).length === 0 && /nothing was copied/.test(reason) && !/secret-word/.test(reason) && (await t.live(".sec-confirm")) === 0, reason);
    await preview();
    check(`vault: ... and COPY TO shows the merge with what is there now (${what})`, /1 new, 0 replaced/.test(await says()) && !/nothing was copied/.test(await says()), await says());
    await copy();
    check(`vault: ... which COPY then writes (${what})`, (await written()).length === 1 && !await says(), await says());
  }
  await t.page.evaluate(() => { window.__old = true; }); await preview();
  check("vault: an older deck-server gets no copy, and the reason names it", (await written()).length === 0 && /: .*too old/.test(await says()) && (await t.live(".sec-confirm")) === 0, await says());
});

// GITHUB SIGN-IN (#201): a poll without an answer ends nothing. `__poll` is what the next polls say: an error, or a state.
const github = () => {
  window.__poll = { state: "pending", user_code: "AB-12", verification_uri: "https://github.com/login/device" }; window.__polls = 0; window.__starts = 0; window.__opened = 0;
  window.__deckAnswer = (cmd, a) => {
    if (cmd === "open_external") { window.__opened++; return null; }
    if (cmd !== "machine_call") return undefined;
    if (a.method === "deck.github.login.start") { window.__starts++; return { login_id: `gh-${window.__starts}` }; }
    if (a.method !== "deck.github.login.status") return undefined;
    window.__polls++;
    return typeof window.__poll === "string" ? Promise.reject(new Error(window.__poll)) : window.__poll;
  };
};
await run("github-sign-in", { storage: CHAT, query: "?xfer=1", init: github }, async (t) => {
  const says = (x) => t.page.evaluate((v) => { window.__poll = v; }, x);
  const seen = () => t.page.evaluate(() => ({ polls: window.__polls, starts: window.__starts, opened: window.__opened }));
  const code = async () => [(await t.page.locator(".prefs .gh-code").allTextContents()).join(), await t.live(".prefs .signin-link a")].join();
  const card = '.prefs button:has-text("SIGN IN TO GITHUB")';
  const start = async () => { await t.page.click(card); await t.settle(1000); };
  await t.page.keyboard.press("Control+,"); await t.settle();
  await t.page.click('.prefs .pnav a:has-text("CONNECTIONS")'); await t.settle();
  await t.page.click('.prefs button:has(:text-is("SIGN IN")) >> nth=0'); await t.settle();
  await start();
  check("github: the code and the link are there, the browser opened once", (await code()) === "AB-12,1" && (await seen()).opened === 1, await code());
  await says("no answer within 20s"); await t.settle(5000);
  const lost = await seen();
  check("github: without contact both stay and the same sign-in is asked about again", (await code()) === "AB-12,1" && lost.polls > 2 && lost.starts === 1, JSON.stringify([await code(), lost]));
  await says({ state: "pending", user_code: "AB-12", verification_uri: "https://github.com/login/device" }); await t.settle(2000);
  check("github: in contact again, the browser is not opened a second time", (await code()) === "AB-12,1" && (await seen()).opened === 1);
  await says("the server refused deck.github.login.status: no such sign-in"); await t.settle(2000);
  check("github: the node knows nothing of it: the reason, and it can be started again", /no such sign-in/.test(await t.page.locator(".prefs").innerText()) && await t.page.locator(card).isEnabled());
  await says({ state: "failed", message: "denied there" }); await start(); await t.settle(2000);
  check("github: it failed: the reason, and it can be started again", /denied there/.test(await t.page.locator(".prefs").innerText()) && await t.page.locator(card).isEnabled());
  await says({ state: "pending", user_code: "CD-34", verification_uri: "https://github.com/login/device" }); await start(); await t.settle(2000);
  await t.page.locator('.prefs button:has(:text-is("CANCEL"))').last().click(); await t.settle();
  const { polls } = await seen();
  await t.settle(5000);
  check("github: CANCEL ends the asking", (await seen()).polls === polls, `${polls} → ${(await seen()).polls}`);
  await t.page.click('.prefs button:has(:text-is("SIGN IN")) >> nth=0'); await t.settle(); await start();
  await says({ state: "done", user: "octo" }); await t.settle(2000);
  check("github: done closes the card", (await code()) === ",0" && (await t.live(card)) === 0);
});

// UPLINK (#261): each pull folds to its heading and keeps it through a refresh, a new pull and a search.
await run("uplink-fold", { storage: {}, query: "?uplink=many&xfer=1" }, async (t) => {
  const { page } = t;
  await page.locator(".titlebar .vtab:nth-of-type(3)").click(); await t.settle();
  // A pull by its range: two pulls of one branch differ in it alone.
  const state = () => page.locator(".upl").evaluateAll((els) => els.map((e) => [e.querySelector(".upd-range").textContent, e.querySelector(".upd-tg").getAttribute("aria-expanded") === "true" && !!e.querySelector(".upd-list")]));
  const folded = async () => (await state()).filter(([, open]) => !open).map(([id]) => id).join();
  check("uplink-fold: every pull is open at first", (await state()).length === 16 && !(await folded()));
  const nth = async (i) => (await state())[i][0];
  const one = await nth(6), name = (i) => page.locator(".upd-hd").nth(i);
  await name(6).locator(".upd-range").click(); await t.settle();
  check("uplink-fold: a click on the heading folds it alone, not the other pull of its branch", await folded() === one, await folded());
  await page.locator(".upd-tg").nth(6).focus(); await page.keyboard.press("Enter"); await t.settle();
  check("uplink-fold: Enter opens it", !(await folded()));
  await page.keyboard.press("Space"); await t.settle();
  check("uplink-fold: Space folds it, the focus stays", await folded() === one && await t.focusedIn(".upd-tg"));
  check("uplink-fold: no control in a control", await page.locator(".uplink :is(button,a) :is(button,a)").count() === 0);
  await page.locator(".upl").nth(7).locator(".upc-ref a").first().evaluate((a) => { a.addEventListener("click", (e) => e.preventDefault()); a.click(); }); await t.settle();
  check("uplink-fold: a link does not fold", await folded() === one);
  await page.locator(".uplink .arc-head .ui-btn").last().click(); await t.settle(1200);
  check("uplink-fold: a refresh with a new pull above keeps it, the new one is open", (await state()).length === 17 && await folded() === one, await folded());
  const all = page.locator(".uplink .arc-head .ui-btn");
  await page.locator(".uplink .arc-q").fill("atlas main"); await t.settle();
  const found = (await state()).length;
  check("uplink-fold: a search opens what it found", found > 2 && found < 17 && !(await folded()));
  await all.nth(0).click(); await t.settle();
  check("uplink-fold: fold all in a search", (await state()).every(([, open]) => !open));
  await page.locator(".uplink .arc-q").fill(""); await t.settle();
  check("uplink-fold: the search over, all is as it was", await folded() === one, await folded());
  await page.locator(".uplink .srv-sec .car").first().click(); await t.settle();
  await all.nth(0).click(); await t.settle();
  await page.locator(".uplink .srv-sec .car").first().click(); await t.settle();
  const left = await state();
  check("uplink-fold: fold all leaves the pulls of a folded node", left.length === 17 && left.every(([, open], i) => open === (i < 6)), JSON.stringify(left.map(([, o]) => +o)));
  await all.nth(1).click(); await t.settle();
  check("uplink-fold: unfold all", !(await folded()));
  const gone = (await state())[7][0];
  await name(7).getByRole("button").last().click(); await t.settle();
  check("uplink-fold: forgetting a pull folds none", !(await state()).some(([id]) => id === gone) && !(await folded()));
  await name(6).locator(".upd-range").click(); await t.settle();
  const last = await folded();
  await page.locator(".titlebar .vtab:nth-of-type(4)").click(); await t.settle();
  await page.locator(".titlebar .vtab:nth-of-type(3)").click(); await t.settle();
  check("uplink-fold: kept when the screen is left", !!last && await folded() === last, await folded());
});

// UPLINK (#191): two nodes with a checkout at the same path show each its own counts.
const samePaths = () => { window.__deckAnswer = (cmd, a) => (cmd !== "uplink_sync" ? undefined : a.server.endsWith("/far") ? Promise.reject(new Error("offline")) : { "C:/Temp/atlas": { behind: a.server.endsWith("/elder") ? 5 : 1, ahead: 0, dirty: false } }); };
await run("uplink-of-node", { storage: CHAT, query: "?xfer=1&node=mixed", init: samePaths }, async (t) => {
  await t.settle(9000);
  const behind = (await t.page.locator(".side .wt-hd .git.behind").allTextContents()).join();
  check("uplink: the same path on two nodes, each with its own count", behind === "1,5", behind);
});

// Deck Config › NODES: REMOVE MACHINE? takes the focus and disarms when it leaves.
// LOADOUT: a call that fails says so in its place; the window stays, and the next try works (#180).
await run("loadout-failures", { query: "?xfer=1" }, async (t) => {
  const refuse = async (calls) => { await t.page.evaluate((c) => { window.__deckRefuse = c; }, calls); };
  const stays = async (what) => check(`${what}: the window and LOADOUT stay`, (await t.live('.vtab:has-text("LOADOUT")')) === 1 && (await t.live("section.harness .hs-mode")) === 1);
  const error = async (sel) => (await t.page.locator(sel).allTextContents()).join();
  await t.page.click('.vtab:has-text("LOADOUT")'); await t.settle();
  await refuse({ harness_read: "no such file" });
  await t.page.click('.hf:has-text("deploy") >> nth=0'); await t.settle();
  check("a file that cannot be read: the reason in the viewer", (await error(".hview [role=alert]")).includes("no such file"), await error(".hview [role=alert]"));
  await stays("a file that cannot be read");
  await refuse({});
  await t.page.click('.hf:has-text("reviewer") >> nth=0'); await t.settle();
  check("... another file opens", (await t.live(".hview .hmd")) === 1 && !(await t.live(".hview [role=alert]")));

  const rescan = async () => { await t.page.click('.arc-head button:has-text("SCAN")'); await t.settle(); };
  await refuse({ "deck.harness.sync.compare": "link down" });
  await t.page.click('.hs-mode button:has-text("SYNC")'); await t.settle();
  check("a comparison that fails: the reason in the list", (await error(".hsync .src-err")).includes("link down"), await error(".hsync .src-err"));
  await stays("a comparison that fails");
  await refuse({}); await rescan();
  check("... SCAN compares again", (await t.live(".hsync .hs-row")) > 0 && !(await t.live(".hsync .src-err")));

  await refuse({ "deck.harness.sync.get": "cannot read it" });
  await t.page.click('.hs-row:has-text("deploy")'); await t.settle();
  check("a content that cannot be read: the reason in the viewer", (await error(".hsync .hview [role=alert]")).includes("cannot read it"), await error(".hsync .hview [role=alert]"));
  await stays("a content that cannot be read");
  await refuse({});
  await t.page.click('.hs-row:has-text("sql-pro")'); await t.settle();
  check("... another row shows its content", (await t.live(".hsync .hview .hs-diff")) === 1 && !(await t.live(".hsync .hview [role=alert]")));

  // APPLY over something that changed after the comparison: its name, the rows anew, no pick left (#188).
  await t.page.dblclick('.hs-row:has-text("sql-pro") .hs-act'); await t.settle();
  await t.page.click('.arc-head button.v-primary'); await t.settle();
  await refuse({ "deck.harness.sync.put": "changed since the comparison: skill/deploy; nothing was written" });
  const picks = () => t.page.locator(".hsync .hs-act.on").count();
  const picked = await picks();
  await t.page.click(".dlgbox.xfer button.v-primary"); await t.settle();
  const notice = await error(".hsync .arc-head .ui-outcome");
  check("a refused APPLY: the dialog closes, the name is shown", !(await t.live(".dlgbox.xfer")) && notice.includes("skill/deploy"), notice);
  await stays("a refused APPLY");
  check("... and the rows are compared again, without the picks", (await t.live(".hsync .hs-row")) > 0 && (await picks()) < picked, `${picked} → ${await picks()}`);
  await refuse({});

  await t.page.evaluate(() => { window.__deckSameMachine = true; }); await rescan();
  check("two entries of one machine: said in the list", (await error(".hsync .src-err")).includes("on the same machine"), await error(".hsync .src-err"));
  await stays("two entries of one machine");
});

// LOADOUT (#240): the areas, the equipment of the chosen one, the file; everything by the keyboard, and the focus comes back.
await run("loadout-equipment", { query: "?loadout=many,secrets" }, async (t) => {
  const text = (sel) => t.page.locator(sel).first().innerText(), files = () => t.live(".eq .hf");
  await t.page.click(".titlebar .vtab:nth-of-type(2)"); await t.settle();
  check("loadout: PERSONAL stands first and is chosen", (await t.live(".lo-area >> nth=0")) === 1 && /personal/i.test(await text(".eq-t .nm")) && (await files()) === 37, String(await files()));
  await t.page.locator(".lo-area", { hasText: "billing-service" }).first().focus(); await t.page.keyboard.press("Enter"); await t.settle();
  check("... Enter on a repository puts it in the middle and keeps the focus", (await text(".eq-t .nm")) === "billing-service" && (await t.focusedIn(".lo-area.sel")) && (await t.live(".eq")) === 1);
  await t.page.selectOption(".eq-do select", { label: "TOOLS" }); await t.settle();
  check("... the group is changed from its plate", (await t.live('.lo-group:has(.lo-hd:has-text("TOOLS")) .lo-area:has-text("billing-service")')) === 2);
  await t.page.locator(".lo-area", { hasText: "billing-service" }).first().dragTo(t.page.locator('.lo-hd:has-text("SERVICES")').first()); await t.settle();
  check("... and by dragging it onto a group", (await t.live('.lo-group:has(.lo-hd:has-text("SERVICES")) .lo-area:has-text("billing-service")')) === 2);
  await t.page.click(".lo-area >> nth=0"); await t.settle();
  await t.page.click('.eq .hf-open:text-is("settings.json")'); await t.settle();
  const shown = await text(".hview .hraw");
  check("... a settings file is shown without its secrets", shown.includes("DEMO_TOKEN") && !/demo-value/.test(shown), shown);
  // Nowhere in the page (#251): text, titles, labels, data, hidden nodes, what is copied.
  const leak = () => t.page.evaluate(() => { const at = document.body.innerHTML.search(/demo-value/); return at < 0 ? "" : document.body.innerHTML.slice(at - 80, at + 40); });
  const copied = () => t.page.evaluate(() => { getSelection().selectAllChildren(document.querySelector(".hview")); const s = String(getSelection()); getSelection().removeAllRanges(); return s; });
  check("... and no part of the page holds one", !(await leak()) && !/demo-value/.test(await copied()), await leak());
  await t.page.click('.eq .hf-open:text-is("deploy")'); await t.settle();
  const said = await copied();
  check("... nor of a Markdown file: front matter, prose, links, code; the rest is read", !(await leak()) && /Run the release pipeline/.test(said) && /REGION/.test(said) && /tracker/.test(said), (await leak()) || said);
  await t.page.fill(".arc-head .arc-q", "demo-value"); await t.settle();
  check("... and a search does not find one", (await t.live(".eq")) === 0);
  await t.page.fill(".arc-head .arc-q", "review"); await t.settle();
  check("... a search shows every area that matches", (await t.live(".eq")) > 10, String(await t.live(".eq")));
  await t.page.fill(".arc-head .arc-q", ""); await t.settle();
  await t.page.setViewportSize({ width: 1100, height: 700 }); await t.settle();
  const row = t.page.locator('.eq .hf-open:text-is("deploy")').first(), seen = (sel) => t.page.locator(sel).first().isVisible();
  if (!(await row.isVisible())) { await t.page.click(".lo-back button"); await t.settle(); }
  await row.focus(); await t.page.keyboard.press("Enter"); await t.settle();
  check("loadout, narrow: a file opens where its area was, the way back has the focus", (await seen(".hview")) && !(await seen(".lo-board")) && (await t.focusedIn(".lo-back")));
  await t.page.keyboard.press("Enter"); await t.settle();
  check("... and returns to its row", !(await seen(".hview")) && (await t.focusedIn('.hf[data-path$="skills/deploy/SKILL.md"]')));
  await t.page.fill(".arc-head .arc-q", "deploy"); await t.settle();
  const second = t.page.locator('.eq:has(.eq-t:has-text("DECK-SERVER")) .hf-open:text-is("deploy")').first(), home = await second.evaluate((e) => e.closest(".eq").dataset.area);
  await second.focus(); await t.page.keyboard.press("Enter"); await t.settle();
  const label = await text(".lo-back button");
  await t.page.keyboard.press("Enter"); await t.settle();
  check("... from a search the way back names the file's area and node, and returns to that row", /personal · deck-server/i.test(label) && (await t.page.evaluate(() => document.activeElement.closest(".eq")?.dataset.area)) === home, label);
  await t.page.fill(".arc-head .arc-q", ""); await t.settle();
});

// LOADOUT with 120 files (#260): the list has all the room until a file is opened, the tags are a filter that opens, and closing a file gives the place back.
await run("loadout-list", { query: "?loadout=full", size: { width: 1440, height: 900 } }, async (t) => {
  const q = (f, ...a) => t.page.evaluate(f, ...a), key = async (...k) => { for (const x of k) await t.page.keyboard.press(x); await t.settle(); };
  const files = () => t.live(".eq .hf"), width = (sel) => t.page.locator(sel).first().evaluate((e) => e.clientWidth), at = () => q(() => document.activeElement.closest(".hf")?.dataset.path ?? document.activeElement.className);
  await t.page.click(".titlebar .vtab:nth-of-type(2)"); await t.settle();
  const whole = await width(".lo-board");
  check("list: no file is open, the list has the room, one heading stands over all kinds", whole > 1100 && !(await t.live(".hview")) && (await t.live(".eq-plate")) === 1 && (await files()) === 120, `${whole} ${await files()}`);
  const cut = () => q(() => [...document.querySelectorAll(".hf-open")].filter((e) => e.scrollWidth > e.clientWidth).length);
  check("... no name is cut, and the dates stand in one column", (await cut()) === 0 && (await q(() => new Set([...document.querySelectorAll(".hf-when")].map((e) => Math.round(e.getBoundingClientRect().right))).size)) === 1, String(await cut()));
  // The filter.
  await t.page.locator(".tf-open").focus(); await key("Enter");
  check("tags: the filter opens in its field and lists every tag", (await t.focusedIn(".tf-hd")) && (await t.live(".tf-list .ui-tag")) >= 35, String(await t.live(".tf-list .ui-tag")));
  await t.page.keyboard.type("migr"); await t.settle();
  check("... the field narrows them", (await t.page.locator(".tf-list .ui-tag").allInnerTexts()).every((x) => /migr/.test(x)) && (await t.live(".tf-list .ui-tag")) === 1);
  await key("Enter");
  check("... Enter takes the first found", (await t.live(".tf-list [aria-pressed=true]")) === 1 && (await files()) === 10, String(await files()));
  await t.page.fill(".tf-hd input", ""); await key("ArrowDown", "ArrowRight", "Enter");
  check("... arrows go between them, one more is any of both", (await t.live(".tf-list [aria-pressed=true]")) === 2 && (await files()) > 10, String(await files()));
  await key("Escape");
  check("... Esc closes it and gives the focus back; the chosen stay in sight", !(await t.live(".tf-pop")) && (await t.focusedIn(".tf-open")) && (await t.live(".tf-on .ui-tag")) === 2);
  await t.page.locator(".tf-on .ui-tag").nth(1).focus(); await key("Enter");
  check("... one is taken off in the line, the focus stays there", (await t.live(".tf-on .ui-tag")) === 1 && (await files()) === 10 && (await t.focusedIn(".tf-on")));
  await t.page.click(".eq-hd >> nth=0"); await t.settle();
  const folded = await files();
  await t.page.click(".tf-on .ui-btn"); await t.settle();
  check("... a kind of the finds folds, RESET shows all again", folded < 10 && !(await t.live(".tf-on")) && (await files()) === 120, `${folded} ${await files()}`);
  // By the keyboard through the list.
  await t.page.locator(".hf-open").first().focus(); await key("ArrowDown", "ArrowDown", "ArrowDown", "ArrowDown", "ArrowDown");
  const first = await at();
  check("list: down goes over the headings to the files, a tip has what is cut", /customer-portal-accessibility-analyze/.test(first) && /with a link to the line/.test(await t.page.locator(".ui-tip").innerText()), first);
  await key("End", "ArrowUp", "ArrowUp", "ArrowUp");
  const row = await at(), box = () => q(() => { const r = document.activeElement.closest(".hf").getBoundingClientRect(), b = document.querySelector(".lo-board").getBoundingClientRect(); return r.top >= b.top && r.bottom <= b.bottom; });
  check("... End goes to the last, in sight", await box(), row);
  await key("Enter");
  check("file: opens beside the list, the focus stays on its row", (await t.live(".hview")) === 1 && (await width(".lo-board")) < whole && (await at()) === row, await at());
  await key("ArrowRight");
  const inFile = await t.focusedIn(".hview");
  await key("Escape");
  check("... right goes into it, Esc closes it: back to the row, all the room", inFile && !(await t.live(".hview")) && (await at()) === row && (await width(".lo-board")) === whole, `${inFile} ${await at()}`);
  await key("Enter"); await t.page.click(".lo-close"); await t.settle();
  check("... and so does its button", !(await t.live(".hview")) && (await at()) === row);
  // Narrow: in the list's place, and back to the same scroll and filter.
  await t.page.setViewportSize({ width: 1100, height: 700 }); await t.settle();
  await t.page.click(".tf-open"); await t.settle();
  const inside = await t.page.locator(".tf-pop").evaluate((e) => { const r = e.getBoundingClientRect(); return r.left >= 0 && r.right <= innerWidth; });
  await t.page.click('.tf-list .ui-tag:has-text("#review")'); await key("Escape");
  await q(() => { document.querySelector(".lo-board").scrollTop = 700; }); await t.settle();
  const n = await files(), top = () => q(() => document.querySelector(".lo-board").scrollTop), was = await top();
  const seen = await q(() => { const r = document.querySelector(".lo-board").getBoundingClientRect(); const e = [...document.querySelectorAll(".hf-open")].find((x) => x.getBoundingClientRect().top > r.top + 200); e.click(); return e.closest(".hf").dataset.path; }); await t.settle();
  const alone = await t.page.locator(".lo-board").isVisible();
  await key("Enter");
  check("narrow: the filter stays in the window; a file stands in the list's place, the way back gives the scroll, the row and the filter", inside && !alone && was > 300 && (await top()) === was && (await at()) === seen && (await files()) === n, JSON.stringify([inside, alone, was, await top(), seen, await at()]));
});

// A repository goes into a group by drag and by the plate's list (#251): one result, and nothing where nothing was meant.
await run("loadout-groups", { query: "?loadout=many", size: { width: 1440, height: 900 } }, async (t) => {
  const go = async (n) => { await t.page.click(`.titlebar .vtab:nth-of-type(${n})`); await t.settle(); };
  const saves = () => t.page.evaluate(() => window.__deckGroupSaves ?? []), last = async () => JSON.stringify((await saves()).at(-1)?.map((g) => [g.id, g.repos]));
  const at = (g) => t.live(`.lo-group:has(.lo-hd:has-text("${g}")) .lo-area:has-text("atlas")`), stood = async () => [await at("TOOLS"), await at("SERVICES"), await at("MAIN")].join();
  const area = t.page.locator(".lo-area", { hasText: "atlas" }).first(), head = (g) => t.page.locator(`.lo-hd:has-text("${g}")`).first(), clean = () => t.live(".lo-group.is-over");
  const pull = async (x, y) => { await area.scrollIntoViewIfNeeded(); const b = await area.boundingBox(); await t.page.mouse.move(b.x + 40, b.y + 10); await t.page.mouse.down(); await t.page.mouse.move(b.x + 50, b.y + 16, { steps: 3 }); await t.page.mouse.move(x, y, { steps: 6 }); await t.settle(100); };
  await go(2);
  check("groups: a name on two nodes stands once on each", (await stood()) === "2,0,0", await stood());
  await area.dragTo(head("SERVICES")); await t.settle();
  const byDrag = await last();
  check("... by drag it goes on both, once", (await stood()) === "0,2,0" && (await saves()).length === 1, `${await stood()} ${byDrag}`);
  await area.click(); await t.settle();
  await t.page.selectOption(".eq-do select", { label: "TOOLS" }); await t.settle(); await t.page.selectOption(".eq-do select", { label: "SERVICES" }); await t.settle();
  check("... by the list the same is stored", (await last()) === byDrag && (await stood()) === "0,2,0", await last());
  await go(1); await go(2);
  check("... and stands there when the screen opens again", (await stood()) === "0,2,0");
  const n = (await saves()).length;
  await area.dragTo(head("SERVICES")); await t.settle();
  check("... onto its own group: nothing is stored", (await saves()).length === n);
  await area.scrollIntoViewIfNeeded(); const to = await head("SERVICES").boundingBox();
  await pull(to.x + 30, to.y + 8);
  const lit = await clean();
  await t.page.keyboard.press("Escape"); await t.settle(); await t.page.mouse.up(); await t.settle();
  check("... Esc in the middle changes nothing and leaves no mark", lit === 1 && (await clean()) === 0 && (await saves()).length === n && (await stood()) === "0,2,0", `${lit} ${await clean()} ${(await saves()).length - n}`);
  await pull(900, 600); await t.page.mouse.up(); await t.settle();
  check("... dropped outside: the same", (await clean()) === 0 && (await saves()).length === n && (await stood()) === "0,2,0");
  await t.page.evaluate(() => { const d = new DataTransfer(); d.setData("text/plain", "atlas"); document.querySelector(".lo-group").dispatchEvent(new DragEvent("drop", { bubbles: true, cancelable: true, dataTransfer: d })); }); await t.settle();
  check("... and what is dropped later is not taken for it", (await saves()).length === n);
  await area.click(); await t.settle();
  await t.page.evaluate(() => { window.__deckGroupsFail = true; });
  await t.page.selectOption(".eq-do select", { label: "TOOLS" }); await t.settle();
  const shown = await t.page.locator(".eq-do select").evaluate((s) => s.selectedOptions[0].text), told = await t.page.locator(".arc-head").innerText();
  check("groups: a save that failed is told and taken back, in the list too", (await stood()) === "0,2,0" && shown === "SERVICES" && /group not saved.*disk is full/i.test(told), `${await stood()} ${shown} ${told}`);
  await t.page.evaluate(() => { window.__deckGroupsFail = false; });
  await area.dragTo(head("TOOLS")); await t.settle();
  check("... the next one clears it", (await stood()) === "2,0,0" && !/not saved/i.test(await t.page.locator(".arc-head").innerText()));
});

// Two nodes whose names begin alike (#250): told apart without a hover, in every look; the sides, the nodes written to and the question agree.
for (const [look, names, size] of [["zen", "long", 1100], ["zen", "equal", 1100], ["classic", "long", 1100], ["netrunner", "long", 1100]]) await run(`sync-names-${look}-${names}`, { query: `?xfer=1&names=${names}`, size: { width: size, height: 700 }, storage: { "deck.appearance": JSON.stringify({ theme: look, mode: look === "netrunner" ? "dark" : "light" }) } }, async (t) => {
  await t.page.click(".titlebar .vtab:nth-of-type(2)"); await t.settle(); await t.page.click(".hs-mode button >> nth=1"); await t.settle();
  await t.page.locator(".hs-row .hs-open").first().click(); await t.settle();
  // What is really in sight of a name: its parts as far as they are not cut.
  const seen = (sel) => t.page.evaluate((sel) => [...document.querySelectorAll(sel)].map((e) => { const b = e.querySelector(".hs-nm .b"); return { tail: b.textContent, whole: b.scrollWidth <= b.clientWidth, room: b.clientWidth }; }), sel);
  const sides = await seen(".hs-side"), cols = await seen(".hs-tri .n:has(.hs-nm)"), ids = () => t.page.locator(".hs-side select").evaluateAll((s) => s.map((x) => [x.value, x.selectedOptions[0].text]));
  const apart = ([a, b]) => a.tail.slice(0, 4) !== b.tail.slice(0, 4) && [a, b].every((x) => x.whole || x.room > 60);
  check(`sync ${look} ${names}: the sides are told apart in the head and over the file`, apart(sides) && apart(cols), JSON.stringify([sides, cols]));
  const was = await ids(), labels = await t.page.locator(".hs-side").allInnerTexts();
  check("... the whole names are in the lists, the roles at them", was[0][1] !== was[1][1] && was.every((x) => x[1].length > 20) && /^HERE/.test(labels[0]) && /^THERE/.test(labels[1]), JSON.stringify([was, labels]));
  await t.page.locator(".hs-pair .ui-btn, .hs-pair button").first().click(); await t.settle();
  const now = await ids();
  check("... swapped: the lists and the rows are the other way round", now[0][0] === was[1][0] && now[1][0] === was[0][0], JSON.stringify(now));
  const acts = await t.page.locator(".hs-act").evaluateAll((a) => a.map((x) => x.getAttribute("aria-label"))), to = (s) => acts.filter((a) => a === s).length;
  const [push, pull] = [to(`→ TO ${now[1][1]}`), to(`← TO ${now[0][1]}`)];
  await t.page.locator(".hsync .hs-do .v-primary").click(); await t.settle();
  const asked = await t.page.locator(".hs-pg").evaluateAll((g) => g.map((x) => [x.querySelector(".hd").textContent.trim(), x.querySelectorAll(".xfer-row").length]));
  check("... the question names the same nodes and as many objects", push + pull > 0 && asked.every(([h, n]) => h.startsWith(`→ TO ${now[1][1]}`) ? n === push : h.startsWith(`← TO ${now[0][1]}`) && n === pull), JSON.stringify([asked, acts]));
  await t.page.locator(".dlgbox .v-primary").click(); await t.settle(1500);
  const puts = await t.page.evaluate(() => window.__deckPuts);
  check("... and these are written to", puts.length === asked.length && puts.every(([s, ids]) => ids.length === (s === now[1][0] ? push : s === now[0][0] ? pull : -1)), JSON.stringify(puts));
});

// SYNC shows the same files (#251): a difference in a secret alone is a difference, its value is not shown; what is sent is whole.
await run("loadout-sync-secrets", { query: "?loadout=secrets&xfer=1", size: { width: 1440, height: 900 } }, async (t) => {
  await t.page.click(".titlebar .vtab:nth-of-type(2)"); await t.settle(); await t.page.click(".hs-mode button >> nth=1"); await t.settle();
  await t.page.locator(".hs-row .hs-open").first().click(); await t.settle();
  const diff = await t.page.locator(".hs-diff").allInnerTexts(), html = await t.page.evaluate(() => document.body.innerHTML);
  check("sync: the difference of a secret is told without the secret", !/demo-value/.test(html) && /- export API_TOKEN=•+\n[^]*\+ export API_TOKEN=•+/.test(diff.join("\n")), diff.join("\n"));
  await t.page.locator(".hsync .hs-do .v-primary").click(); await t.settle(); await t.page.locator(".dlgbox .v-primary").click(); await t.settle(1500);
  const sent = await t.page.evaluate(() => Object.values(window.__deckPut ?? {}).flatMap((o) => Object.values(o?.files ?? {})).map(atob).join("\n"));
  check("... and what is sent is the file itself", /export API_TOKEN=demo-value-(here|there)/.test(sent) && !sent.includes("•"), sent.slice(0, 200));
});

// ARCHIVES: a run is shown whole by the pointer and by the keyboard, one at a time; an action in the row does not choose it.
await run("archive-rows", { storage: TERM }, async (t) => {
  await t.page.locator(".vtab:has([data-icon='nav.archive'])").click(); await t.settle();
  await t.page.locator(".awt").first().click(); await t.settle();
  const full = ".ss.as.is-full", more = t.page.locator(".ss.as .ac-more");
  await more.nth(0).focus(); await t.page.keyboard.press("Enter"); await t.settle();
  check("archive: Enter on the description shows the run whole, the focus stays", (await t.live(full)) === 1 && (await more.nth(0).getAttribute("aria-expanded")) === "true" && (await more.nth(0).evaluate((el) => el === document.activeElement)));
  await t.page.locator(".ss.as .ac-when").nth(1).click(); await t.settle();
  check("archive: a click on another row moves the choice there", (await t.live(full)) === 1 && (await more.nth(1).getAttribute("aria-expanded")) === "true");
  await t.page.locator(".ss.as .v-danger").nth(0).click(); await t.settle(100);
  check("archive: DELETE arms and leaves the choice", (await t.live(".ss.as .is-armed")) === 1 && (await more.nth(1).getAttribute("aria-expanded")) === "true");
  await more.nth(1).focus(); await t.page.keyboard.press("Enter"); await t.settle();
  check("archive: Enter again folds it", (await t.live(full)) === 0);
});

// ARCHIVES, the tree (#262): one step to the right a level, the same columns on all of them, the arrow before the name and clear of DELETE.
for (const width of [1920, 1100]) await run(`archive-tree-${width}`, { storage: TERM, query: "?archive=tree", size: { width, height: 900 } }, async (t) => {
  await t.page.locator(".vtab:has([data-icon='nav.archive'])").click(); await t.settle();
  const folds = t.page.locator(".awt .arc-fold");
  await folds.nth(0).focus(); await t.page.keyboard.press("Enter"); await t.settle();
  check("archive tree: Enter on the arrow unfolds, the focus stays", (await t.live(".ss.as")) === 3 && (await folds.nth(0).evaluate((e) => e === document.activeElement && e.getAttribute("aria-expanded") === "true")));
  const at = await t.page.evaluate(() => {
    const xs = (sel, edge) => [...new Set([...document.querySelectorAll(sel)].map((e) => Math.round(e.getBoundingClientRect()[edge])))];
    return { left: [".arp", ".awt", ".ss.as"].flatMap((s) => xs(s, "left")), columns: [[".ac-cnt", "right"], [".ac-when", "right"], [".ac-stat", "left"], [".ac-acts", "right"]].map(([s, e]) => xs(s, e)), heads: [3, 4, 5, 6].map((i) => document.querySelectorAll(".ac-head>span")[i].getBoundingClientRect()).map((b, i) => Math.round(i === 2 ? b.left : b.right)) };
  });
  check("... each level stands 16px further in", at.left.length === 3 && at.left[1] - at.left[0] === 16 && at.left[2] - at.left[1] === 16, JSON.stringify(at.left));
  check("... and the columns stand under their heads on every level", at.columns.every((c, i) => c.length === 1 && Math.abs(c[0] - at.heads[i]) <= 1), JSON.stringify(at));
  await t.page.locator(".awt .v-danger").nth(0).click(); await t.settle(100);
  const acts = await t.page.locator(".awt .ac-acts").nth(0).boundingBox();
  await t.page.mouse.click(acts.x + 4, acts.y + acts.height / 2); await t.settle();
  check("... DELETE arms, and nothing at the actions folds the worktree", (await t.live(".awt .is-armed")) === 1 && (await t.live(".ss.as")) === 3);
  await t.page.locator(".awt .awt-path").nth(0).click(); await t.settle();
  check("... a click on the line folds it", (await t.live(".ss.as")) === 0);
  const of = (name) => t.page.evaluate((n) => [...document.querySelectorAll(".agrp")].find((g) => g.querySelector(".agrp-t").textContent.trim().toLowerCase() === n)?.nextElementSibling?.querySelectorAll(".arp").length, name);
  const had = await of("atlas");
  await t.page.locator(".arp").nth(0).dragTo(t.page.locator("button.agrp-t").nth(0)); await t.settle();
  check("... a repository dragged onto a group's heading moves there", (await of("atlas")) === had + 1, `${had} ${await of("atlas")}`);
  await t.page.locator(".arc-q").fill("import-retries"); await t.settle();
  check("... the filter leaves what matches, unfolded", (await t.live(".arp")) === 2 && (await t.live(".ss.as")) === 5, `${await t.live(".arp")} ${await t.live(".ss.as")}`);
  const says = (sel) => t.page.locator(`${sel} .v-danger`).evaluateAll((l) => [...new Set(l.map((b) => b.getAttribute("aria-label")))].join("|"));
  check("... whole worktrees of a part of a repository: DELETE WORKTREE, but no DELETE REPO", (await says(".awt")) === "DELETE WORKTREE" && !(await says(".arp")).includes("REPO"), `${await says(".awt")} ${await says(".arp")}`);
  await t.page.locator(".awt .v-danger").nth(0).click(); await t.settle(100);
  const id = await t.page.locator(".ss.as .ac-id").nth(0).getAttribute("title");
  await t.page.locator(".arc-q").fill(id); await t.settle();
  check("... one run of several: neither the worktree nor the repository can go, and what was armed is not", (await t.live(".ss.as")) === 1 && !/WORKTREE|REPO/.test(`${await says(".awt")}${await says(".arp")}`) && (await t.live(".awt .is-armed")) === 0, `${await says(".awt")} ${await says(".arp")}`);
});

// The palette: the cursor's row is in view at the end of a long list, and a list that scrolls under a still pointer does not take the cursor.
await run("palette-long", { storage: TERM, query: "?orchestra=big" }, async (t) => {
  await t.page.locator(".side button").first().focus();
  const had = await t.page.evaluate(() => { window.__had = document.activeElement; return window.__had.tagName; });
  await t.page.keyboard.press("Control+k"); await t.settle();
  const box = await t.page.locator(".palette-list").boundingBox();
  await t.page.mouse.move(box.x + 40, box.y + 30); await t.settle();
  const at = () => t.page.evaluate(() => { const l = document.querySelector(".palette-list"), rows = [...l.querySelectorAll(".menu-item")], i = rows.findIndex((r) => r.classList.contains("cur")); const a = l.getBoundingClientRect(), b = rows[i].getBoundingClientRect(); return { i, n: rows.length, seen: b.top >= a.top - 1 && b.bottom <= a.bottom + 1 }; });
  const from = (await at()).i;
  for (let i = 0; i < 30; i++) await t.page.keyboard.press("ArrowDown");
  await t.settle();
  const now = await at();
  check("palette: thirty arrows down move thirty rows, and the row is in view", now.i === Math.min(from + 30, now.n - 1) && now.seen && now.n > 31, JSON.stringify({ from, ...now }));
  await t.page.keyboard.press("Escape"); await t.settle();
  check("palette: Esc gives the focus back", await t.page.evaluate(() => document.activeElement === window.__had), had);
});

await run("armed-confirm", {}, async (t) => {
  await t.page.keyboard.press("Control+,"); await t.settle();
  const confirm = '.prefs button:has-text("REMOVE MACHINE?")';
  await t.page.click('.prefs .gone button[aria-label^="remove machine"]'); await t.settle();
  check("armed confirm: CONFIRM replaces the first button", (await t.live(confirm)) === 1);
  check("armed confirm: it takes the focus", (await t.active()).text === "REMOVE MACHINE?", (await t.active()).text);
  await t.page.keyboard.press("Tab"); await t.settle();
  check("armed confirm: focus leaving it disarms", (await t.live(confirm)) === 0 && (await t.live('.prefs .gone button[aria-label^="remove machine"]')) === 1);
  await t.page.click('.prefs .gone button[aria-label^="remove machine"]'); await t.settle();
  await t.page.keyboard.press("Escape"); await t.settle();
  check("armed confirm: Esc disarms, Deck Config stays", (await t.live(confirm)) === 0 && (await t.live(".prefs")) === 1);
});

// LEXICON and THEME switches at run time (#21): the words change, nothing is remounted, no cursor
// or focus moves. The switch goes through the app's own appearance module (the same module
// instance Vite serves to the app), as the Appearance settings will.
const appearance = (t, call) => t.page.evaluate(async (c) => { const m = await import("/src/appearance.ts"); m[c[0]](c[1]); }, call);
const switches = [["lexicon", ["setLexiconPreference", "standard"]], ["theme", ["setThemePreference", "plain-fixture"]], ["mode", ["setModePreference", "light"]]];
for (const [what, call] of switches) {
  await run(`${what}-switch`, { storage: TERM }, async (t) => {
    const row = '.side .ss:has(.nm:text-is("tests"))';
    const head = () => t.page.locator(".side .ui-region-hd").first().innerText();
    await t.page.locator(row).first().evaluate((el) => { window.__row = el; });
    const head0 = await head();
    await t.page.keyboard.press("Control+k"); await t.settle();
    await t.page.keyboard.press("ArrowDown"); await t.page.keyboard.press("ArrowDown"); await t.settle();
    const palette = () => t.page.evaluate(() => {
      const rows = [...document.querySelectorAll(".palette .palette-list > *")];
      if (!window.__rows) window.__rows = rows;
      return { cur: rows.findIndex((r) => r.classList.contains("cur")), same: rows.length === window.__rows.length && rows.every((r, i) => r === window.__rows[i]), title: document.querySelector(".palette .ui-region-t")?.textContent ?? "", focused: document.activeElement?.classList.contains("palette-input") ?? false };
    });
    const before = await palette();
    await appearance(t, call); await t.settle();
    const after = await palette();
    const rowSame = await t.page.locator(row).first().evaluate((el) => el === window.__row && el.isConnected);
    if (what === "lexicon") check("lexicon switch: the words change at once", (await head()) !== head0 && after.title !== before.title, `${head0} → ${await head()}, ${before.title} → ${after.title}`);
    else check(`${what} switch: the words stay`, (await head()) === head0 && after.title === before.title);
    check(`${what} switch: a tree row is the same node`, rowSame);
    check(`${what} switch: the open palette keeps its rows and its cursor`, after.same && after.cur === before.cur && before.cur === 2, JSON.stringify({ before, after }));
    check(`${what} switch: the palette input keeps the focus`, after.focused);
    await t.page.keyboard.press("Escape"); await t.settle();
  });
}

// An open context menu follows a lexicon switch.
await run("lexicon-switch-menu", { storage: CHAT }, async (t) => {
  await t.page.locator('.side .ui-region-hd:has-text("IDENTITIES")').first().evaluate((el) => el.scrollIntoView({ block: "start" }));
  await t.settle();
  await t.page.click(".side .bio:has-text('SPARE')", { button: "right" }); await t.settle();
  const items = () => t.page.locator(".menu .menu-item").allInnerTexts();
  const before = (await items()).join(" | ");
  await appearance(t, ["setLexiconPreference", "standard"]); await t.settle();
  const after = (await items()).join(" | ");
  check("lexicon switch: an open context menu shows the new words", /SWITCH IDENTITY/.test(before) && /SWITCH ACCOUNT/.test(after) && !/IDENTITY/.test(after), `${before} → ${after}`);
});

// EFFECTS follow the theme at run time (#19): Netrunner → the plain fixture → Netrunner.
// Decorative timers are counted by an instrument installed after load (it wraps the page's fake
// setTimeout / setInterval / requestAnimationFrame and keeps those created from the effect
// modules, by stack: src/theme/fx.ts and what runs through it). Under the fixture nothing of the
// kind is pending or scheduled for 2 s and no CSS animation is declared; the tree, the figures,
// the scroll and the focus stay; back on Netrunner the same number of chains runs again.
const countFx = () => {
  const FX = /\/src\/(theme\/fx|components\/(glitch|entrance))\.ts/;
  const live = new Map(); let calls = 0;
  const wrap = (set, clear, kind) => {
    const s = window[set].bind(window), c = window[clear].bind(window);
    window[set] = (fn, ...a) => {
      const fx = FX.test(new Error().stack ?? "");
      let id;
      id = s(typeof fn === "function" ? (...x) => { if (kind !== "interval") live.delete(`${kind}:${id}`); return fn(...x); } : fn, ...a);
      if (fx) { calls++; live.set(`${kind}:${id}`, true); }
      return id;
    };
    window[clear] = (id) => { live.delete(`${kind}:${id}`); return c(id); };
  };
  wrap("setTimeout", "clearTimeout", "timeout");
  wrap("setInterval", "clearInterval", "interval");
  wrap("requestAnimationFrame", "cancelAnimationFrame", "frame");
  window.__fx = { live: () => live.size, calls: () => calls, reset: () => { calls = 0; } };
};
await run("effects-switch", { storage: CHAT, query: "?hotquota" }, async (t) => {
  const p = t.page;
  await p.evaluate(countFx);
  await t.settle(6000); // every chain under the instrument: the title's alone, a bar at rest has none (#246)
  const hot = await p.locator(".ui-q-bar.q2, .ui-q-bar.q3").count();
  const chains = await p.evaluate(() => window.__fx.live());
  check("effects: Netrunner runs one glitch chain for the title and none for the yellow/red bars at rest", hot >= 2 && chains === 1, `${chains} chains, ${hot} hot bars`);
  // State to keep: a tree row node, the figures, the sidebar's scroll, the focus.
  const state = () => p.evaluate(() => ({
    row: window.__row === document.querySelector('.side .ss .nm') && !!window.__row?.isConnected,
    figures: [...document.querySelectorAll(".ui-q-pc")].map((e) => e.textContent).join(" "),
    tree: [...document.querySelectorAll(".side .ss .nm, .side .rp-hd .nm")].map((e) => e.textContent).join("|"),
    scroll: document.querySelector(".side").scrollTop,
    focus: document.activeElement === window.__focus,
  }));
  await p.evaluate(() => { window.__row = document.querySelector(".side .ss .nm"); const side = document.querySelector(".side"); window.__focus = side.querySelector(".tr-btn.repo.cy"); window.__focus.focus({ preventScroll: true }); side.scrollTop = 140; });
  await t.settle(200);
  const before = await state();
  // The scroll offset is kept; the browser's scroll anchoring may move it by what the other
  // theme's type changes above the anchored row (a pixel or two), never back to the top.
  const kept = (a, b) => a.row && b.figures === a.figures && b.tree === a.tree && b.scroll > 0 && Math.abs(b.scroll - a.scroll) <= 2 && b.focus;
  const switchTo = (theme) => p.evaluate(async (th) => { const m = await import("/src/appearance.ts"); m.setThemePreference(th); }, theme);

  await switchTo("plain-fixture"); await t.settle();
  await p.evaluate(() => window.__fx.reset());
  await t.settle(2000);
  const fx = await p.evaluate(() => ({ live: window.__fx.live(), calls: window.__fx.calls() }));
  check("effects: under the fixture no decorative timer or frame is pending or scheduled for 2 s", fx.live === 0 && fx.calls === 0, JSON.stringify(fx));
  const anim = await p.evaluate(() => {
    const out = [];
    for (const el of document.querySelectorAll("*")) for (const ps of [null, "::before", "::after"]) {
      const n = getComputedStyle(el, ps).animationName;
      if (n && n !== "none") out.push(`${el.className || el.tagName}${ps ?? ""}:${n}`);
    }
    return out;
  });
  const ours = anim.filter((a) => !/xterm/.test(a));
  check("effects: under the fixture no CSS animation is declared (xterm's own cursor aside: #20)", ours.length === 0, ours.slice(0, 8).join(", "));
  // What the contour of a row draws with a cut of 0: its four corners, 1px outside the box.
  const SQUARE = "polygon(-1px -1px, calc(100% + 1px) -1px, calc(100% + 1px) calc(100% - 1px), calc(100% - 1px) calc(100% + 1px), -1px calc(100% + 1px))";
  const look = await p.evaluate(() => {
    const g = document.querySelector(".glitch");
    const bg = [document.querySelector(".side"), document.querySelector(".main"), document.body].map((e, i) => getComputedStyle(e, i === 2 ? "::before" : null).backgroundImage);
    return {
      calm: !!g && !g.classList.contains("hot") && [...g.children].every((c) => !c.style.transform && !c.style.clipPath),
      pictures: bg.some((b) => /url\(/.test(b)),
      pattern: getComputedStyle(document.body, "::before").backgroundImage,
      gx: !document.querySelector(".ui-q-gx"),
      square: getComputedStyle(document.querySelector(".side .ss"), "::before").clipPath,
      bars: [...document.querySelectorAll(".ui-q-bar")].map((b) => ({ w: b.getBoundingClientRect().width, n: b.querySelectorAll(":scope > i").length, on: b.querySelectorAll(":scope > i.on").length, pct: b.parentElement.querySelector(".ui-q-pc")?.textContent })),
    };
  });
  check("effects: the title is plain text again (no burst class, no inline offsets)", look.calm);
  check("effects: no pictures and no pattern under the fixture", !look.pictures && look.pattern === "none", JSON.stringify(look.pattern));
  check("effects: the bars have no glitch layers at rest", look.gx);
  check("effects: chamfers collapse to rectangles", look.square === SQUARE, look.square);
  // The fixture's segments are 10px with 2px gaps: the bars are recounted at the same width.
  const recount = look.bars.every((b) => b.w <= 0 || b.n === Math.max(Math.floor((b.w + 2) / 12), b.w >= 6 ? 1 : 0));
  check("effects: the bars are recounted for the fixture's segment size at the same width", recount, JSON.stringify(look.bars.slice(0, 4)));
  const lit = look.bars.every((b) => { const pct = parseFloat(b.pct); if (!Number.isFinite(pct) || b.n < 1) return true; if (pct <= 0) return b.on === 0; if (pct >= 100) return b.on === b.n; return b.on === Math.min(b.n - 1, Math.max(1, Math.round((pct / 100) * b.n))); });
  check("effects: each bar lights the whole segments of its figure (no sweep left half-way)", lit, JSON.stringify(look.bars.slice(0, 4)));
  const mid = await state();
  check("effects: tree, figures, scroll and focus are kept through the switch", mid.row && kept(before, mid), JSON.stringify({ before, mid }));

  await switchTo("netrunner"); await t.settle(200);
  await p.evaluate(() => window.__fx.reset());
  await t.settle(6000);
  const back = await p.evaluate(() => ({ live: window.__fx.live(), calls: window.__fx.calls() }));
  check("effects: back on Netrunner the effects run again, the same chains, none doubled", back.calls > 0 && back.live === chains, JSON.stringify({ back, chains }));
  const after = await state();
  check("effects: tree, figures, scroll and focus are kept on the way back", after.row && kept(before, after), JSON.stringify({ before, after }));
  const pics = await p.evaluate(() => getComputedStyle(document.querySelector(".side")).backgroundImage);
  check("effects: Netrunner's backdrop is back", /bg-left\.jpg/.test(pics), pics);
});

// LIMIT BARS AT REST (#246): a bar whose figure stands has no animation, no timer's frame and no glitch
// layer; a new figure is answered once, by the fill and (yellow, red) one short burst. In a hidden
// window nothing of it runs, and the figure is right on the return. Reduced motion: no burst.
const QUIET = () => {
  window.__bursts = 0; window.__writes = 0;
  new MutationObserver((ms) => { for (const m of ms) {
    for (const n of m.addedNodes) if (n.classList?.contains("ui-q-gx")) window.__bursts++;
    if ((m.target.nodeType === 1 ? m.target : m.target.parentElement)?.closest(".ui-quota")) window.__writes++;
  } }).observe(document, { childList: true, subtree: true, attributes: true, characterData: true });
  let pct = [7, 4, 93, 76];
  window.__figures = (...v) => { pct = v; };
  const w = (i, countdown) => ({ pct: pct[i], ...(countdown ? { countdown } : {}) });
  window.__deckAnswer = (cmd, args) => cmd === "accounts_call" && args.method === "list" ? { activeAccountNumber: 1, managed: true, signedIn: true, accounts: [
    { number: 1, email: "one@example.com", alias: "MAIN", active: true, usage: { fiveHour: w(0, "14m"), sevenDay: w(1, "6d 5h") } },
    { number: 2, email: "two@example.com", alias: "SPARE", active: false, usage: { fiveHour: w(2), sevenDay: w(3) } }] } : undefined;
};
await runReal("quota-still", { storage: CHAT, query: "?hotquota", init: QUIET }, async (t) => {
  const p = t.page;
  const read = () => p.evaluate(() => ({
    bursts: window.__bursts, writes: window.__writes, layers: document.querySelectorAll(".ui-q-gx").length,
    moving: document.getAnimations().filter((a) => a.effect.target?.closest(".ui-quota")).length,
    figures: [...document.querySelectorAll(".bio .ui-q-pc")].map((e) => e.textContent).join(" "),
    whole: [...document.querySelectorAll(".bio .ui-q-bar")].every((b) => { const n = b.querySelectorAll(":scope > i").length, on = b.querySelectorAll(":scope > i.on").length, v = parseFloat(b.parentElement.querySelector(".ui-q-pc").textContent); return on === (v <= 0 ? 0 : v >= 100 ? n : Math.min(n - 1, Math.max(1, Math.round((v / 100) * n)))); }),
  }));
  // The accounts are read every 15 s.
  const figures = async (...v) => { await p.evaluate((x) => window.__figures(...x), v); await p.waitForFunction((x) => [...document.querySelectorAll(".bio .ui-q-pc")].map((e) => e.textContent).join() === x, v.map((n) => `${n}%`).join(), { timeout: 20_000 }); await t.wait(900); };
  const a = await read(); await t.wait(6000); const b = await read();
  check("limit bars: for 6 s at rest nothing is written, animated or glitched", b.writes === a.writes && b.bursts === a.bursts && !b.layers && !b.moving, JSON.stringify({ a, b }));
  check("limit bars: whole segments and exact percent", b.whole && b.figures === "7% 4% 93% 76%", JSON.stringify(b));
  await figures(8, 4, 100, 76);
  const c = await read();
  check("limit bars: a new figure in red is answered by one burst, then the bar is still again", c.bursts === b.bursts + 1 && !c.layers && !c.moving && c.whole && c.figures === "8% 4% 100% 76%", JSON.stringify({ b, c }));
  // A hidden window gets no frames: they are held here, and given on the return.
  await p.evaluate(() => { const raf = window.requestAnimationFrame; window.__held = new Map(); let n = 1e9; const drop = window.cancelAnimationFrame; window.requestAnimationFrame = (f) => { window.__held.set(++n, f); return n; }; window.cancelAnimationFrame = (id) => { window.__held.delete(id) || drop(id); }; window.__back = () => { window.requestAnimationFrame = raf; for (const f of window.__held.values()) raf(f); }; });
  await figures(8, 4, 95, 76);
  const h = await read();
  await p.evaluate(() => window.__back()); await t.wait(900);
  const r = await read();
  check("limit bars: without frames (a hidden window) no burst starts; on the return the bars are right and still", h.bursts === c.bursts && !h.layers && r.bursts <= h.bursts + 1 && !r.layers && !r.moving && r.whole, JSON.stringify({ h, r }));
  await p.emulateMedia({ reducedMotion: "reduce" });
  await figures(8, 4, 91, 76);
  const d = await read();
  check("limit bars: with reduced motion the new figure stands at once, without a burst", d.bursts === r.bursts && !d.layers && d.whole && d.figures === "8% 4% 91% 76%", JSON.stringify({ r, d }));
});

// THEME SWITCH with a terminal open and output streaming (#20): both xterms take the new palette in
// place. Checked: the same xterm elements, the same buffer length, the browser selection in the chat
// kept, no new subscription and no command but pane reads for the output ticks; the ground, the ink
// and Deck's dialogue tint change (the tint once the selection is gone), new output keeps coming, and
// the way back restores Netrunner's values.
await run("terminal-theme-switch", { storage: TERM }, async (t) => {
  // The pane's text is scripted (src/tauri.ts test hook): a long dialogue that grows on each tick.
  await t.page.evaluate(() => {
    window.__n = 0; window.__rev = 1000;
    const line = (i) => [`❯ question ${i} about the deck`, "", `● answer ${i}: the terminal keeps its buffer while the theme changes`, "", `  plain output ${i}`, ""];
    window.__deckPaneRead = (paneId) => paneId === "w1:p1" ? { text: Array.from({ length: window.__n }, (_, i) => line(i)).flat().join("\n"), revision: window.__rev } : { text: "PS> ", revision: 0 };
    window.__stream = (k) => { window.__n += k; window.__rev += 2; window.__deckEmit("herdr://event", { server: "herdr", event: "pane_output_changed", data: { type: "pane_output_changed", pane_id: "w1:p1", workspace_id: "w1", revision: window.__rev } }); };
    window.__xterm = document.querySelector(".xterm-host").xterm; window.__xtermInput = document.querySelector(".xterm-input").xterm;
    window.__xtermEl = window.__xterm.element; window.__xtermInputEl = window.__xtermInput.element;
  });
  const term = () => t.page.evaluate(() => {
    const host = document.querySelector(".xterm-host .xterm"), input = document.querySelector(".xterm-input .xterm");
    const rows = host.querySelector(".xterm-rows"), xterm = document.querySelector(".xterm-host").xterm;
    const sel = window.getSelection();
    return {
      same: xterm === window.__xterm && document.querySelector(".xterm-input").xterm === window.__xtermInput && host === window.__xtermEl && input === window.__xtermInputEl && host.isConnected && input.isConnected,
      lines: xterm.buffer.active.length,
      bg: getComputedStyle(host.querySelector(".xterm-viewport")).backgroundColor,
      fg: getComputedStyle(rows).color,
      inputBg: input ? getComputedStyle(input.querySelector(".xterm-viewport")).backgroundColor : "",
      tints: [...new Set([...rows.querySelectorAll("span[style]")].map((e) => e.style.color).filter(Boolean))].sort().join(" "),
      selection: sel && sel.rangeCount && !sel.isCollapsed && host.contains(sel.anchorNode) ? sel.toString() : "",
      listen: JSON.stringify(window.__deckCalls.listen),
      invoke: { ...window.__deckCalls.invoke },
    };
  });
  /** Commands run since `a`, other than reading panes and the tree (output ticks and the poll do that). */
  const otherCalls = (a, b) => Object.keys(b.invoke).filter((k) => !/^herdr_(pane_read|tree)$/.test(k) && b.invoke[k] !== a.invoke[k]);
  const stream = async (k) => { await t.page.evaluate((n) => window.__stream(n), k); await t.settle(600); };
  const switchTo = async (theme, mode) => { await appearance(t, ["setThemePreference", theme]); await appearance(t, ["setModePreference", mode]); await t.settle(300); };
  const NR_TINTS = "rgb(143, 245, 184) rgb(255, 246, 168)", LIGHT_TINTS = "rgb(107, 79, 0) rgb(25, 100, 63)";

  await stream(40);
  const before = await term();
  check("terminal theme switch: the scripted output is in the buffer, past the screen", before.lines > 100 && before.tints === NR_TINTS, JSON.stringify({ lines: before.lines, tints: before.tints }));
  // A selection of the chat text, the browser's way (inside the text nodes of two rows near the bottom).
  await t.page.evaluate(() => {
    const rows = [...document.querySelectorAll(".xterm-host .xterm-rows > div")].filter((r) => /answer|output/.test(r.textContent));
    const texts = (r) => { const w = document.createTreeWalker(r, NodeFilter.SHOW_TEXT), out = []; let n; while ((n = w.nextNode())) if (/\S/.test(n.textContent)) out.push(n); return out; };
    const a = texts(rows[rows.length - 3])[1], bs = texts(rows[rows.length - 2]), b = bs[bs.length - 2];
    window.getSelection().setBaseAndExtent(a, 0, b, b.textContent.length);
  });
  const sel0 = (await term()).selection;

  await switchTo("plain-fixture", "light");
  const light = await term();
  check("terminal theme switch: the same xterm instances (nothing re-created)", light.same);
  check("terminal theme switch: the buffer keeps its length", light.lines === before.lines, `${before.lines} → ${light.lines}`);
  check("terminal theme switch: the selection in the chat is kept", sel0.length > 4 && light.selection === sel0, `${JSON.stringify(sel0)} → ${JSON.stringify(light.selection)}`);
  check("terminal theme switch: the ground and the ink change, in both xterms", light.bg === "rgb(252, 252, 251)" && light.inputBg === light.bg && light.fg === "rgb(31, 35, 40)" && before.bg === "rgb(8, 4, 6)" && before.fg === "rgb(207, 233, 234)", JSON.stringify([before.bg, before.fg, light.bg, light.inputBg, light.fg]));
  check("terminal theme switch: no subscription, no command but reads", light.listen === before.listen && otherCalls(before, light).length === 0, `${before.listen} → ${light.listen}; ${otherCalls(before, light)}`);

  await stream(10);
  const more = await term();
  check("terminal theme switch: output keeps streaming into the same terminal", more.same && more.lines > light.lines && more.tints.includes("rgb(107, 79, 0)"), JSON.stringify({ lines: [light.lines, more.lines], tints: more.tints }));
  await t.page.evaluate(() => window.getSelection().removeAllRanges()); await t.settle(300);
  const retinted = await term();
  check("terminal theme switch: with the selection gone Deck's dialogue tint is the theme's, lines unchanged", retinted.tints === LIGHT_TINTS && retinted.lines === more.lines && retinted.same, JSON.stringify({ tints: retinted.tints, lines: [more.lines, retinted.lines] }));

  await switchTo("netrunner", "dark");
  const back = await term();
  check("terminal theme switch: back to Netrunner: its ground, ink and tints, same instances and lines", back.same && back.bg === before.bg && back.fg === before.fg && back.inputBg === before.inputBg && back.tints === NR_TINTS && back.lines === retinted.lines,
    JSON.stringify({ bg: back.bg, fg: back.fg, tints: back.tints, lines: [retinted.lines, back.lines] }));
  check("terminal theme switch: no subscription or other command over the whole run", back.listen === before.listen && otherCalls(before, back).length === 0, `${otherCalls(before, back)}`);
});

// DECK CONFIG › OPTICS (#22): the three choices, by keyboard and by mouse, through the UI. Each applies
// at once (data-theme / data-mode on <html>, a known label), Deck Config stays open on the same
// section with the focus on the control used, a terminal (or a chat and its unsaved draft) is the same
// node, a Key Vault field keeps its unsaved text, System follows the OS while it runs, another window's
// change is taken over, and after a reload the choice is back. A broken stored record gives the defaults.
const html = (t) => t.page.evaluate(() => ({ theme: document.documentElement.dataset.theme, mode: document.documentElement.dataset.mode }));
const stored = (t) => t.page.evaluate(() => { try { return JSON.parse(localStorage.getItem("deck.appearance")); } catch { return null; } });
const group = (n) => `.prefs .ui-choice >> nth=${n}`;
/** A choice by its name: what else a group offers, and in which order, does not matter. */
const radio = (n, name) => `${group(n)} >> [role=radio]:has-text("${name}")`;
/** Where the keyboard is: the radio's group (0 theme, 1 mode, 2 lexicon) and label; the section shown. */
const where = (t) => t.page.evaluate(() => {
  const a = document.activeElement;
  const groups = [...document.querySelectorAll(".prefs .ui-choice")];
  return {
    group: groups.indexOf(a?.closest(".ui-choice")), text: (a?.textContent ?? "").trim(), checked: a?.getAttribute("aria-checked") ?? "",
    section: document.querySelector(".prefs .pnav a.sel")?.textContent?.trim() ?? "", head: document.querySelector(".prefs .pbody:not([hidden]) .phead h3")?.textContent ?? "",
    prefs: document.querySelector(".prefs") === window.__prefs, term: !!window.__term && window.__term.isConnected && document.querySelector(".xterm") === window.__term,
    chat: !!window.__chat && window.__chat.isConnected && document.querySelector(".chat-log") === window.__chat,
  };
});
const openOptics = async (t, label = "OPTICS") => {
  await t.page.keyboard.press("Control+,"); await t.settle();
  await t.page.click(`.prefs .pnav a:has-text("${label}")`); await t.settle();
};

// PANE SWITCH (#190): from the switch on nothing of the pane before is shown, whatever still comes of it. Each read waits for `__read(pane, answer)`.
const heldReads = () => {
  window.__reads = [];
  window.__deckAnswer = (cmd, a) => (cmd === "herdr_pane_read" ? new Promise((ok, no) => window.__reads.push({ pane: a.paneId, ok, no })) : undefined);
  window.__read = (pane, text) => { for (const r of window.__reads.filter((x) => x.pane === pane)) { window.__reads.splice(window.__reads.indexOf(r), 1); if (text === null) r.no(new Error(`no answer of ${pane}`)); else r.ok({ read: { text, revision: 0 } }); } };
  window.__box = (words, typed) => `● ${words}\n\n${"─".repeat(40)}\n❯ ${typed}\n${"─".repeat(40)}`;
};
await run("terminal-pane-switch", { storage: TERM, init: heldReads }, async (t) => {
  const A = "w1:p1", B = "w1:p2";
  const answer = async (pane, text, ms = 400) => { await t.page.evaluate(([p, x]) => window.__read(p, x), [pane, text]); await t.settle(ms); };
  const box = (words, typed) => t.page.evaluate(([w, x]) => window.__box(w, x), [words, typed]);
  const shows = () => t.page.evaluate(() => {
    const text = (sel) => { const b = document.querySelector(sel).xterm.buffer.active; return Array.from({ length: b.length }, (_, i) => b.getLine(i).translateToString(true)).join("\n").trim(); };
    return { chat: text(".xterm-host"), input: text(".xterm-input"), head: document.querySelector(".term .th .right").textContent, asked: window.__reads.map((r) => r.pane), frames: document.querySelectorAll(".xterm-host .dlg").length };
  });
  const tab = async (name, ms = 100) => { await t.page.click(`.tabs .tab:has-text("${name}")`); await t.settle(ms); };
  await answer(A, await box("words of the first", "typed one"));
  const first = await shows();
  check("pane switch: the first pane is there", /words of the first/.test(first.chat) && /typed one/.test(first.input), JSON.stringify(first));
  await t.page.click(".xterm-host"); await t.settle(3000);
  const caret = await t.focusedIn(".xterm-input");
  const waits = (await shows()).asked;
  await tab("tests");
  const at = await shows();
  check("pane switch: at once neither text nor input line of the first", !at.chat && !at.input && !at.frames, JSON.stringify(at));
  check("pane switch: the second is read without waiting for the first", waits.includes(A) && at.asked.includes(B), JSON.stringify([waits, at.asked]));
  await answer(A, await box("late words", "late line"));
  const late = await shows();
  check("pane switch: a late answer of the first shows nothing", !late.chat && !late.input, JSON.stringify(late));
  await answer(B, null);
  const failed = await shows();
  check("pane switch: the second failed: its reason, not the first's screen", /no answer of w1:p2/.test(failed.head) && !failed.chat && !failed.input, JSON.stringify(failed));
  await t.settle(10500);
  await answer(B, await box("words of the second", "typed two"));
  const second = await shows();
  check("pane switch: then the second's own", /words of the second/.test(second.chat) && /typed two/.test(second.input) && !/no answer/.test(second.head), JSON.stringify(second));

  // The switch comes while xterm still writes what was read.
  await t.settle(10500);
  const back = await t.page.evaluate(async ([p, x]) => {
    const held = window.__reads.some((r) => r.pane === p);
    window.__read(p, x);
    for (let i = 0; i < 20; i++) await Promise.resolve();
    [...document.querySelectorAll(".tabs .tab")].find((e) => /main/i.test(e.textContent)).click();
    return held && window.__reads.map((r) => r.pane);
  }, [B, await box("written while leaving", "left one")]);
  await t.settle(400);
  const gone = await shows();
  check("pane switch: a write under way leaves nothing behind", !gone.chat && !gone.input && back && back.includes(A), JSON.stringify([gone, back]));
  await answer(A, null);
  await tab("tests");
  check("pane switch: an error stays with its pane", !/no answer/.test((await shows()).head), (await shows()).head);
  await t.settle(10500);
  await answer(B, "PS> ");
  check("pane switch: a shell after it: only its own", (await shows()).chat === "PS>" , JSON.stringify(await shows()));
  await tab("main"); await t.page.click(".xterm-host"); await answer(A, await box("words of the first", "typed one"));
  check("pane switch: the caret is in the input line", caret && await t.focusedIn(".xterm-input"));
});

await run("appearance-settings", { storage: TERM }, async (t) => {
  await t.page.emulateMedia({ colorScheme: "light" });
  const vault = '.prefs .pbody:has(h3:text-is("KEY VAULT")) input.ui-field >> nth=0';
  await t.page.keyboard.press("Control+,"); await t.settle();
  await t.page.click('.prefs .pnav a:has-text("KEY VAULT")'); await t.settle();
  const hasVault = (await t.page.locator(vault).count()) > 0;
  if (hasVault) await t.page.fill(vault, "UNSAVED_KEY");
  await t.page.click('.prefs .pnav a:has-text("OPTICS")'); await t.settle();
  await t.page.evaluate(() => { window.__prefs = document.querySelector(".prefs"); window.__term = document.querySelector(".xterm"); });
  const h0 = await html(t);
  check("appearance: defaults are Netrunner, dark", h0.theme === "netrunner" && h0.mode === "dark", JSON.stringify(h0));
  const states = await t.page.locator(radio(1, "DARK")).evaluateAll(() => [...document.querySelectorAll(".prefs .ui-choice")[1].children].map((b) => `${b.textContent}:${b.getAttribute("aria-checked")}:${b.getAttribute("aria-disabled") ?? ""}:${b.tabIndex}`));
  check("appearance: Netrunner offers Dark; Light and System are disabled, one tab stop", JSON.stringify(states) === JSON.stringify(["DARK:true::0", "LIGHT:false:true:-1", "SYSTEM:false:true:-1"]), JSON.stringify(states));

  // Lexicon by keyboard: focus the checked one, ArrowRight.
  await t.page.focus(`${group(2)} >> [aria-checked=true]`);
  await t.page.keyboard.press("ArrowRight"); await t.settle();
  let w = await where(t);
  check("appearance (keyboard): lexicon switch applies at once (section name, heading)", w.section === "APPEARANCE" && w.head === "APPEARANCE", JSON.stringify(w));
  check("appearance (keyboard): the focus stays on the control used, now checked", w.group === 2 && w.text === "STANDARD" && w.checked === "true", JSON.stringify(w));
  check("appearance (keyboard): Deck Config and the terminal are the same nodes", w.prefs && w.term, JSON.stringify(w));
  check("appearance (keyboard): only the lexicon is stored as changed", JSON.stringify(await stored(t)) === JSON.stringify({ v: 1, theme: "netrunner", mode: "dark", lexicon: "standard" }), JSON.stringify(await stored(t)));

  // Theme by mouse: the fixture.
  const fixture = radio(0, "TEST FIXTURE");
  await t.page.click(fixture); await t.settle();
  w = await where(t);
  const h1 = await html(t);
  check("appearance (mouse): theme switch applies at once", h1.theme === "plain-fixture" && h1.mode === "dark", JSON.stringify(h1));
  check("appearance (mouse): the clicked choice keeps the focus, same section, same nodes", w.group === 0 && w.checked === "true" && /TEST FIXTURE/.test(w.text) && w.section === "APPEARANCE" && w.prefs && w.term, JSON.stringify(w));

  // Mode by keyboard: Dark → Light → System (follows the OS at run time).
  await t.page.focus(`${group(1)} >> [aria-checked=true]`);
  await t.page.keyboard.press("ArrowRight"); await t.settle();
  w = await where(t);
  check("appearance (keyboard): mode switch to Light applies at once, focus on LIGHT", (await html(t)).mode === "light" && w.group === 1 && w.text === "LIGHT" && w.checked === "true" && w.prefs && w.term, JSON.stringify([await html(t), w]));
  await t.page.keyboard.press("ArrowRight"); await t.settle();
  const sysLight = await html(t);
  await t.page.emulateMedia({ colorScheme: "dark" }); await t.settle();
  const sysDark = await html(t);
  w = await where(t);
  check("appearance: System follows the OS while Deck runs", sysLight.mode === "light" && sysDark.mode === "dark" && w.text === "SYSTEM" && w.checked === "true", JSON.stringify([sysLight, sysDark, w]));

  // Back to Netrunner (Dark only): System is kept as the choice, the line says what is shown.
  await t.page.click(radio(0, "NETRUNNER")); await t.settle();
  const note = await t.page.locator(".prefs .set-row").nth(1).locator(".set-h").textContent();
  const s1 = await stored(t);
  check("appearance: a family without the stored mode shows its own and keeps the choice", (await html(t)).theme === "netrunner" && (await html(t)).mode === "dark" && s1.mode === "system" && s1.lexicon === "standard" && /SYSTEM is not available for NETRUNNER — showing DARK/.test(note ?? ""), JSON.stringify([s1, note]));
  await t.page.click(fixture); await t.settle();
  check("appearance: back on the fixture, System is shown again; the lexicon never moved", (await html(t)).theme === "plain-fixture" && (await stored(t)).mode === "system" && (await stored(t)).lexicon === "standard");

  if (hasVault) {
    await t.page.click('.prefs .pnav a:has-text("SECRETS")'); await t.settle();
    check("appearance: a Key Vault field keeps its unsaved text through the switches", (await t.page.inputValue('.prefs .pbody:has(h3:text-is("SECRETS")) input.ui-field >> nth=0')) === "UNSAVED_KEY");
  } else check("appearance: a Key Vault field to type into", false, "no field in the stand-in's Key Vault");

  // Another window writes the record: this one takes it over.
  const other = await t.page.context().newPage();
  await other.goto(`${url}/`, { waitUntil: "domcontentloaded" });
  await other.evaluate(() => localStorage.setItem("deck.appearance", JSON.stringify({ v: 1, theme: "plain-fixture", mode: "light", lexicon: "netrunner" })));
  await other.close();
  await t.settle();
  w = await where(t);
  check("appearance: another window's change is taken over (storage event)", (await html(t)).mode === "light" && w.section === "KEY VAULT" && w.prefs && w.term, JSON.stringify([await html(t), w]));

  // After a reload the choice is back.
  await t.page.reload({ waitUntil: "load" }); await t.settle(2500);
  const h2 = await html(t);
  await openOptics(t, "OPTICS");
  const checked = await t.page.locator(".prefs .ui-choice [aria-checked=true]").allTextContents();
  check("appearance: after a reload the choice is restored", h2.theme === "plain-fixture" && h2.mode === "light" && JSON.stringify(checked) === JSON.stringify(["PLAIN · TEST FIXTURE", "LIGHT", "NETRUNNER"]), JSON.stringify([h2, checked]));
});

await run("appearance-settings-chat", { storage: CHAT }, async (t) => {
  await t.page.click(".chat-row textarea"); await t.page.keyboard.type("a draft not sent"); await t.settle();
  await openOptics(t);
  await t.page.evaluate(() => { window.__prefs = document.querySelector(".prefs"); window.__chat = document.querySelector(".chat-log"); });
  await t.page.click(radio(2, "STANDARD")); await t.settle();
  await t.page.click(radio(0, "ZEN")); await t.settle();
  const w = await where(t);
  check("appearance: a chat is the same node through lexicon and theme switches", w.chat && w.prefs && w.section === "APPEARANCE", JSON.stringify(w));
  await t.page.keyboard.press("Escape"); await t.settle();
  check("appearance: the chat's unsent draft is kept", (await t.page.inputValue(".chat-row textarea")) === "a draft not sent");
});

await run("appearance-invalid", { storage: { ...TERM, "deck.appearance": '{"v":1,"theme":"../x","mode":"neon","lexicon":"klingon"}' } }, async (t) => {
  const h = await html(t);
  await openOptics(t);
  const checked = await t.page.locator(".prefs .ui-choice [aria-checked=true]").allTextContents();
  check("appearance: an invalid stored record gives the defaults", h.theme === "netrunner" && h.mode === "dark" && JSON.stringify(checked) === JSON.stringify(["NETRUNNER", "DARK", "NETRUNNER"]), JSON.stringify([h, checked]));
});

// ROLES that Netrunner paints alike are told apart by their consumers (#23). Under Netrunner Dark the
// accent (a primary button's fill) and the selection (Deck Config's selected section) are the same
// cyan, the danger hue (a danger button's contour) and the brand (the active view tab) the same red,
// and each shows exactly its v0.21.1 colour. Under the fixture, in both modes, every one of them and
// the selected tree row has its own colour: a consumer that read the wrong role would show it here.
// Back on Netrunner the original colours return.
await run("role-split", { storage: TERM }, async (t) => {
  await t.page.keyboard.press("Control+,"); await t.settle();
  const look = () => t.page.evaluate(() => {
    const cs = (sel, ps = null) => { const e = document.querySelector(sel); return e ? getComputedStyle(e, ps) : null; };
    const row = cs(".side .ss.sel", "::before");
    return {
      accent: cs(".prefs .ui-btn.v-primary", "::before")?.backgroundColor,
      selected: cs(".prefs .pnav a.sel", "::after")?.backgroundColor,
      danger: cs(".prefs .ui-btn.v-danger", "::before")?.borderTopColor,
      brand: cs(".vtab.on")?.backgroundColor,
      // The plate of the chosen run; as a framed plate (#259) its fill is a gradient that begins with this colour.
      row: row?.backgroundImage === "none" ? row.backgroundColor : row?.backgroundImage.split("linear-gradient").at(-1).match(/rgba?\([^)]*\)/)?.[0],
    };
  });
  const NR = { accent: "rgb(103, 224, 227)", selected: "rgb(103, 224, 227)", danger: "rgb(255, 43, 74)", brand: "rgb(255, 43, 74)", row: "rgb(255, 43, 74)" };
  const nr = await look();
  check("role split: Netrunner Dark paints accent and selection alike, danger, brand and the chosen run alike", JSON.stringify(nr) === JSON.stringify(NR), JSON.stringify(nr));
  for (const mode of ["dark", "light"]) {
    await appearance(t, ["setThemePreference", "plain-fixture"]); await appearance(t, ["setModePreference", mode]); await t.settle(300);
    const fx = await look();
    const values = Object.values(fx);
    check(`role split: under the fixture (${mode}) accent, selection, danger, brand and the selected row each have their own colour`,
      values.every(Boolean) && new Set(values).size === values.length && values.every((v, i) => v !== Object.values(NR)[i]), JSON.stringify(fx));
  }
  await appearance(t, ["setThemePreference", "netrunner"]); await appearance(t, ["setModePreference", "dark"]); await t.settle(300);
  const back = await look();
  check("role split: back on Netrunner Dark every consumer shows its original colour again", JSON.stringify(back) === JSON.stringify(NR), JSON.stringify(back));
});

// A→B→A without piling up (#23): theme Netrunner → fixture → Netrunner, lexicon Netrunner ↔ Standard and
// mode dark ↔ light (under the fixture, and under Netrunner where light is not available), three rounds,
// with a terminal open. Counted from before the first load (init script): live event listeners on any
// target (window, document, elements, media queries), observing MutationObservers, targets watched by Resize/IntersectionObservers, and the theme engine's
// onThemeApplied subscribers; from after load, pending timeouts and frames and live intervals. After
// every round all of them are back where they started.
const countLive = () => {
  const ids = new WeakMap(); let next = 0;
  const idOf = (o) => { if (!ids.has(o)) ids.set(o, ++next); return ids.get(o); };
  const cap = (o) => (typeof o === "boolean" ? o : !!o?.capture);
  const listeners = new Map();
  const key = (target, type, l, o) => `${idOf(target)}|${type}|${idOf(l)}|${cap(o)}`;
  const P = EventTarget.prototype, add = P.addEventListener, remove = P.removeEventListener;
  P.addEventListener = function (type, l, o) { if (l && (typeof l === "function" || typeof l === "object")) { const k = key(this, type, l, o); if (!listeners.has(k)) listeners.set(k, new WeakRef(this)); } return add.call(this, type, l, o); };
  P.removeEventListener = function (type, l, o) { if (l) listeners.delete(key(this, type, l, o)); return remove.call(this, type, l, o); };
  const mql = window.MediaQueryList?.prototype;
  if (mql?.addListener) {
    const al = mql.addListener, rl = mql.removeListener;
    mql.addListener = function (l) { if (l) listeners.set(key(this, "change", l, false), new WeakRef(this)); return al.call(this, l); };
    mql.removeListener = function (l) { if (l) listeners.delete(key(this, "change", l, false)); return rl.call(this, l); };
  }
  const mo = new Set();
  const MOP = MutationObserver.prototype, obs = MOP.observe, disc = MOP.disconnect;
  MOP.observe = function (...a) { mo.add(this); return obs.apply(this, a); };
  MOP.disconnect = function () { mo.delete(this); return disc.call(this); };
  // Resize / IntersectionObserver: the stand-in's own classes are in place (its init runs first).
  const watched = (Ctor) => {
    const live = new Map();
    const PR = Ctor.prototype, o = PR.observe, u = PR.unobserve, d = PR.disconnect;
    PR.observe = function (el, ...a) { if (!live.has(this)) live.set(this, new Set()); live.get(this).add(el); return o.call(this, el, ...a); };
    PR.unobserve = function (el) { live.get(this)?.delete(el); return u.call(this, el); };
    PR.disconnect = function () { live.delete(this); return d.call(this); };
    return () => [...live.values()].reduce((n, s) => n + s.size, 0);
  };
  const ro = watched(window.ResizeObserver), io = watched(window.IntersectionObserver);
  const describe = (t) => t === window ? "window" : t === document ? "document" : t instanceof Element ? `${t.tagName.toLowerCase()}.${[...t.classList].join(".")}` : t?.constructor?.name ?? "?";
  window.__liveList = () => [...listeners.entries()].filter(([, r]) => { const t = r.deref(); return t && (!(t instanceof Node) || t.isConnected); }).map(([k, r]) => `${describe(r.deref())} ${k.split("|")[1]}`).sort();
  window.__live = () => ({
    // A listener on a node that left the document and was collected no longer counts.
    listeners: [...listeners.values()].filter((r) => { const t = r.deref(); return t && (!(t instanceof Node) || t.isConnected); }).length,
    mutationObservers: mo.size, resizeTargets: ro(), intersectionTargets: io(),
  });
};
/**
 * Page-side, after load: pending timeouts and frames, live intervals. (Playwright's fake clock is
 * installed after the init scripts and replaces the timer functions, so these are wrapped once the
 * page has loaded; timers created before are not seen, which is why the baseline is taken after a
 * few seconds: a recurring chain has re-armed itself under the wrapper by then.)
 */
const countTimers = () => {
  const pending = { timeout: new Set(), frame: new Set(), interval: new Set() };
  const wrap = (set, clear, kind) => {
    const s = window[set], c = window[clear];
    window[set] = function (fn, ...a) {
      let id;
      const run = typeof fn === "function" ? function (...x) { if (kind !== "interval") pending[kind].delete(id); return fn.apply(this, x); } : fn;
      id = s.call(window, run, ...a);
      pending[kind].add(id);
      return id;
    };
    window[clear] = function (id) { pending[kind].delete(id); return c.call(window, id); };
  };
  wrap("setTimeout", "clearTimeout", "timeout");
  wrap("setInterval", "clearInterval", "interval");
  wrap("requestAnimationFrame", "cancelAnimationFrame", "frame");
  window.__timers = () => ({ timeouts: pending.timeout.size, frames: pending.frame.size, intervals: pending.interval.size });
};

const switchCycles = async (t) => {
  const p = t.page;
  await p.evaluate(countTimers);
  const live = async () => ({ ...(await p.evaluate(() => window.__live())), ...(await p.evaluate(() => window.__timers())), themeSubscribers: await p.evaluate(async () => (await import("/src/theme/engine.ts")).themeSubscribers()) });
  const set = async (...calls) => { for (const c of calls) await appearance(t, c); await t.settle(300); };
  await t.settle(14_000); // the notices of the stand-in's own events are gone by then
  const base = await live();
  const list0 = await p.evaluate(() => window.__liveList());
  check("switch cycles: the instruments see the app (listeners, an observer, timers, a theme subscriber)", base.listeners > 10 && base.resizeTargets > 0 && base.timeouts > 0 && base.themeSubscribers > 0, JSON.stringify(base));
  for (let round = 1; round <= 3; round++) {
    await set(["setThemePreference", "plain-fixture"]);
    await set(["setThemePreference", "netrunner"]);
    await set(["setLexiconPreference", "standard"]);
    await set(["setLexiconPreference", "netrunner"]);
    await set(["setModePreference", "light"]);
    await set(["setModePreference", "dark"]);
    await set(["setThemePreference", "plain-fixture"], ["setModePreference", "light"]);
    await set(["setLexiconPreference", "standard"]);
    await set(["setModePreference", "dark"]);
    await set(["setLexiconPreference", "netrunner"]);
    await set(["setThemePreference", "netrunner"]);
    await t.settle(6000);
    const now = await live();
    const diff = Object.keys(base).filter((k) => now[k] !== base[k]).map((k) => `${k} ${base[k]} → ${now[k]}`);
    if (now.listeners !== base.listeners) {
      const list = await p.evaluate(() => window.__liveList());
      diff.push(`added: ${list.filter((x) => !list0.includes(x)).join("; ")}; gone: ${list0.filter((x) => !list.includes(x)).join("; ")}`);
    }
    check(`switch cycles: round ${round}: every count is back at the start`, diff.length === 0, diff.join(", "));
  }
  check("switch cycles: Netrunner Dark with Netrunner words at the end", JSON.stringify(await html(t)) === JSON.stringify({ theme: "netrunner", mode: "dark" }));
  console.log(`     counts at the start and after each round: ${JSON.stringify(base)}`);
  // The counts can see a leak: a planted subscriber, listener, observer and interval each show.
  await p.evaluate(async () => {
    (await import("/src/theme/engine.ts")).onThemeApplied(() => {});
    window.addEventListener("resize", () => {});
    new MutationObserver(() => {}).observe(document.body, { childList: true });
    new ResizeObserver(() => {}).observe(document.body);
    setInterval(() => {}, 1000);
  });
  const leak = await live();
  const seen = ["themeSubscribers", "listeners", "mutationObservers", "resizeTargets", "intervals"].filter((k) => leak[k] === base[k] + 1);
  check("switch cycles: a planted subscriber, listener, observers and interval each show in the counts", seen.length === 5, JSON.stringify({ base, leak }));
};
await run("switch-cycles", { storage: TERM, init: countLive }, switchCycles);
await run("switch-cycles-chat", { storage: CHAT, init: countLive }, switchCycles);

// Names in the strip: whole with room; without it the agent's word is readable or gone, with its dot.
await runReal("tab-names", { query: "?tabs=20", storage: { ...CHAT, "deck.dock": '{"open":"quickhacks","pinned":{"quickhacks":true}}' }, init: () => {} }, async (t) => {
  const p = t.page;
  await p.evaluate(() => { window.__all = { tabs: [...window.__deckTrial.tabs], panes: [...window.__deckTrial.panes] }; });
  const keep = (n) => p.evaluate((k) => {
    const T = window.__deckTrial, ids = new Set(window.__all.tabs.filter((x) => x.workspace_id === "w1").slice(0, k).map((x) => x.tab_id));
    for (const l of ["tabs", "panes"]) T[l].splice(0, T[l].length, ...window.__all[l].filter((x) => x.workspace_id !== "w1" || ids.has(x.tab_id)));
    window.__deckEmit("herdr://event", { server: "deck-server/try", event: "layout_updated" });
  }, n);
  const look = () => p.evaluate(() => {
    const bar = document.querySelector(".tabs"), strip = bar.querySelector(".tab-list");
    return { tight: bar.classList.contains("tight"), free: bar.querySelector(".tab-nav").getBoundingClientRect().left - bar.querySelector(".add").getBoundingClientRect().right, scrolls: strip.scrollWidth > strip.clientWidth + 1,
      tabs: [...strip.querySelectorAll(".tab")].map((x) => {
        const [a, sep, w] = [".tab-a", ".tab-sep", ".tab-w"].map((s) => x.querySelector(s)), seen = (e) => !!e && getComputedStyle(e).visibility === "visible", cut = (e) => e.scrollWidth > e.clientWidth + 1;
        return { on: x.classList.contains("on"), word: seen(a), dot: seen(sep), wordCut: !!a && seen(a) && cut(a), wordWidth: a?.clientWidth ?? 0, nameCut: cut(w) };
      }) };
  });
  const all = (l, n) => l.tabs.length === n && l.tabs.every((x) => x.word === x.dot && (!x.wordCut || x.wordWidth >= 30));
  for (const [theme, mode] of [["netrunner", "dark"], ["classic", "light"], ["zen", "light"]]) {
    await appearance(t, ["setThemePreference", theme]); await appearance(t, ["setModePreference", mode]);
    for (const width of [1100, 1440]) {
      await p.setViewportSize({ width, height: 700 });
      const seen = {};
      for (const n of [20, 3, 1]) { await keep(n); await t.wait(500); seen[n] = await look(); }
      const one = seen[1], three = seen[3], whole = (l) => !l.tight && !l.scrolls && l.tabs.every((x) => x.word && !x.wordCut && !x.nameCut);
      check(`tab names: ${theme}, ${width}: one tab is whole`, all(one, 1) && whole(one) && one.free > 0, JSON.stringify(one));
      check(`tab names: ${theme}, ${width}: three are whole, or together do not fit`, all(three, 3) && (three.tight || whole(three)), JSON.stringify(three));
      check(`tab names: ${theme}, ${width}: twenty scroll, the run on screen keeps its name`, all(seen[20], 20) && seen[20].tight && seen[20].scrolls && !seen[20].tabs.find((x) => x.on).nameCut, JSON.stringify(seen[20].tabs.slice(0, 4)));
    }
  }
});

// The title bar (#216, #235): the window's buttons and a place to drag by first, sections without room in a menu.
await runReal("title-sections", { query: "", storage: { ...TERM, "deck.dock": '{"open":null}' }, init: () => {} }, async (t) => {
  const p = t.page;
  const look = () => p.evaluate(() => {
    const bar = document.querySelector(".titlebar"), hit = (el) => { const r = el.getBoundingClientRect(); return r.right <= innerWidth && r.left >= 0 && el.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2)); };
    const tabs = [...bar.querySelectorAll(".vtab:not(.vmore)")];
    let bare = 0, run = 0;
    for (let x = 0; x < innerWidth; x++) { run = document.elementFromPoint(x, 20)?.hasAttribute("data-tauri-drag-region") ? run + 1 : 0; bare = Math.max(bare, run); }
    return {
      bare, fixed: [...bar.querySelectorAll(".gear, .win button")].every(hit), on: tabs.filter((x) => x.classList.contains("on")).every(hit),
      shown: tabs.filter((x) => !x.classList.contains("out")).every(hit), out: tabs.filter((x) => x.classList.contains("out")).map((x) => x.querySelector("[data-icon^=nav]").dataset.icon.slice(4)),
      more: !bar.querySelector(".vmore").classList.contains("out"), notes: !bar.querySelector(".vtabs.brief"), focus: document.activeElement?.className ?? "",
    };
  });
  const resize = async (width) => { await p.setViewportSize({ width, height: 700 }); await t.wait(250); };
  const good = (l) => l.fixed && l.on && l.shown && l.bare >= 50 && l.more === l.out.length > 0;
  for (const [theme, mode] of [["netrunner", "dark"], ["classic", "light"], ["classic", "dark"], ["zen", "light"], ["zen", "dark"]]) {
    await appearance(t, ["setThemePreference", theme]); await appearance(t, ["setModePreference", mode]);
    for (const lexicon of ["netrunner", "standard", "zen"]) {
      await appearance(t, ["setLexiconPreference", lexicon]);
      const all = [];
      for (const w of [1920, 1440, 1280, 1100]) { await resize(w); all.push(await look()); }
      check(`title bar: ${theme} ${mode}, ${lexicon}: every section, the gear, the window's buttons and room to drag at 1920 to 1100`, all.every((l) => good(l) && !l.out.length), JSON.stringify(all));
    }
  }
  await appearance(t, ["setThemePreference", "netrunner"]); await appearance(t, ["setLexiconPreference", "netrunner"]);
  await p.click(".vtab:has([data-icon='nav.telemetry'])");
  const narrow = [];
  for (const w of [1000, 900, 800, 700, 600, 500]) { await resize(w); narrow.push(await look()); }
  const outs = narrow.map((l) => l.out.length);
  check("title bar: narrower, sections leave from the end, never the active one", narrow.every((l) => good(l) && !l.out.includes("telemetry")) && outs.every((n, i) => !i || n >= outs[i - 1]) && outs.at(-1) > 1 && narrow.some((l) => !l.notes && !l.out.length), JSON.stringify(narrow));

  const rows = () => p.locator(".section-menu [role=menuitem]").count();
  await p.focus(".vmore"); await p.keyboard.press("Enter"); await p.waitForTimeout(350);
  const n = await rows(), at = () => p.evaluate(() => [...document.querySelectorAll(".section-menu [role=menuitem]")].indexOf(document.activeElement));
  const first = await at();
  await p.keyboard.press("ArrowDown"); const down = await at();
  await p.keyboard.press("ArrowUp"); await p.keyboard.press("ArrowUp"); const wrap = await at();
  check("title bar: the menu has every hidden section, the arrows go round", n === outs.at(-1) && first === 0 && down === 1 && wrap === n - 1, JSON.stringify({ n, first, down, wrap }));
  await p.keyboard.press("Escape"); await t.wait(400);
  check("title bar: Esc closes the menu, the focus is back on its button", (await t.live(".section-menu")) === 0 && (await t.focusedIn(".vmore")));
  await p.keyboard.press("ArrowDown"); await t.wait(350); await p.keyboard.press("Enter"); await t.wait(400);
  const l = await look();
  check("title bar: Enter opens the section, whose tab stands in the bar with the focus", (await t.live(".section-menu")) === 0 && good(l) && l.out.includes("telemetry") && (await t.focusedIn(".vtab.on")), JSON.stringify(l));
  await p.click(".vmore"); await t.wait(350); await p.mouse.click(300, 400); await t.wait(400);
  check("title bar: a press outside closes the menu", (await t.live(".section-menu")) === 0);
  await p.click(".vmore"); await t.wait(350); await resize(1440);
  check("title bar: with room again there is no menu and no button", (await t.live(".section-menu")) === 0 && !(await look()).more);
});
await runReal("dock-draft", { query: "?tabs=20", storage: { ...CHAT, "deck.dock": '{"open":null}' }, init: () => {} }, async (t) => {
  const p = t.page, now = () => p.evaluate(() => [document.querySelector(".chat-row textarea")?.value, document.querySelector(".tab.on")?.title]);
  await p.click(".chat-row textarea"); await p.keyboard.type("half a thought");
  const was = JSON.stringify(await now()), seen = [];
  for (const tab of ["quickhacks", "constructs", "constructs"]) { await p.click(`.dock-tab[data-tab=${tab}]`); await t.wait(400); seen.push(JSON.stringify(await now()), await t.live(".dock-tab.on")); }
  check("dock: opening, changing and folding its panel leaves the run and the draft as they are", was.includes("half a thought") && seen.join() === [was, 1, was, 1, was, 0].join(), JSON.stringify([was, seen]));
});

// THE TAB STRIP (#105): 30 tabs with long names. In real time and with the browser's own
// ResizeObserver (the other tests replace it), so a resize loop would show here.
const watchResize = () => {
  window.__ro = { calls: 0, errors: [] };
  window.addEventListener("error", (e) => window.__ro.errors.push(e.message));
  const Real = window.ResizeObserver;
  window.ResizeObserver = class extends Real {
    constructor(cb) { super((es, o) => { if (es.some((e) => e.target.closest(".tabs"))) window.__ro.calls++; cb(es, o); }); }
  };
};
await runReal("tab-strip", { query: "?tabs=30", storage: { "deck.selectedPane": "deck-server/try|w1:p31", "deck.dock": '{"open":false}' }, init: watchResize }, async (t) => {
  const p = t.page;
  const tab = (n) => `.tab-list .tab >> nth=${n}`;
  const look = () => p.evaluate(() => {
    const strip = document.querySelector(".tab-list"), on = strip.querySelector(".tab.on"), s = strip.getBoundingClientRect(), a = on.getBoundingClientRect();
    const tabs = [...strip.children], here = document.activeElement, f = here?.getBoundingClientRect();
    const hit = (el) => { const r = el.getBoundingClientRect(); return el.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2)); };
    return {
      on: tabs.indexOf(on), count: tabs.length, scroll: strip.scrollLeft, room: s.width,
      shown: a.left >= s.left - 1 && (a.right <= s.right + 1 || Math.abs(a.left - s.left) <= 1),
      at: tabs.indexOf(here), atShown: !!f && f.left >= s.left - 1 && f.right <= s.right + 1, stops: tabs.filter((x) => x.tabIndex === 0).length,
      // Every control beside the tabs is under the pointer at its middle, and the names left some room.
      nav: [...document.querySelectorAll(".tabs > .add, .tab-nav button")].map((b) => [b.className, hit(b)]),
      names: [...document.querySelectorAll(".tab-nav .nm")].map((n) => Math.round(n.getBoundingClientRect().width)),
      outer: document.querySelector(".tabs").scrollLeft,
    };
  });
  const reach = (l, n) => l.nav.length === n && l.nav.every(([, ok]) => ok) && l.outer === 0;
  const announce = async () => { await p.evaluate(() => window.__deckEmit("herdr://event", { server: "deck-server/try", event: "layout_updated" })); await t.wait(500); };
  const status = async (n, s) => { await p.evaluate(([id, st]) => { for (const l of ["tabs", "panes", "agents"]) for (const x of window.__deckTrial[l]) if (x.tab_id === id) x.agent_status = st; }, [`w1:t${n}`, s]); await announce(); };
  const resize = async (width) => { await p.setViewportSize({ width, height: 900 }); await t.wait(300); };
  const wheel = async (dy) => { await p.hover(".tab-list"); await p.mouse.wheel(0, dy); await t.wait(200); };

  // The stand-in's other chat asks at the start: that offer is not this test's.
  await p.click(".nav-offer .x"); await t.wait(300);
  let l = await look();
  check("tab strip: the shown session's tab is in view at the start, + and the star beside it", l.count === 30 && l.on === 29 && l.shown && reach(l, 2), JSON.stringify(l));

  // An offer comes while the user types.
  await p.click(".chat-row textarea"); await p.keyboard.type("draft");
  await status(5, "working"); await status(5, "idle");
  // (Right after a node was linked its news waits up to 2 s for the others: one notification.)
  await p.waitForSelector(".nav-offer", { timeout: 5000 });
  const typing = await p.evaluate(() => document.activeElement === document.querySelector(".chat-row textarea"));
  const wide = l.room;
  l = await look();
  check("tab strip: an offer takes room, not the focus or the session, and the tab stays in view", l.room < wide && typing && l.on === 29 && l.shown && reach(l, 4), JSON.stringify({ l, typing }));
  await p.click(".nav-offer .x"); await t.wait(300);
  l = await look();
  check("tab strip: dismissing the offer gives the room back", l.room === wide && l.on === 29 && l.shown && reach(l, 2), JSON.stringify(l));

  // BACK appears with the first change of session.
  await wheel(-20000);
  await p.click(tab(0)); await t.wait(400);
  l = await look();
  check("tab strip: the wheel reaches the first tab, a click opens it and leaves no focus on it", l.on === 0 && l.shown && l.at === -1 && reach(l, 3), JSON.stringify(l));
  await p.click(tab(8)); await t.wait(400);
  await wheel(20000);
  await p.click(tab(29)); await t.wait(400);
  await status(5, "working"); await status(5, "blocked");
  l = await look();
  check("tab strip: BACK and an offer beside the last tab", l.on === 29 && l.shown && reach(l, 5) && l.names.length === 2, JSON.stringify(l));
  for (const width of [1100, 900, 760, 1440]) {
    await resize(width);
    l = await look();
    check(`tab strip: ${width} wide, the same tab is in view and everything beside it in reach`, l.on === 29 && l.shown && reach(l, 5) && l.names.every((w) => width < 900 || w >= 80), JSON.stringify(l));
  }

  // Looks and words, each alone.
  const node = await p.locator(tab(29)).elementHandle();
  for (const [theme, mode] of [["zen", "light"], ["zen", "dark"], ["classic", "light"], ["classic", "dark"], ["netrunner", "dark"]]) {
    await appearance(t, ["setThemePreference", theme]); await appearance(t, ["setModePreference", mode]); await t.wait(400);
    l = await look();
    check(`tab strip: ${theme} ${mode}: in view, in reach`, l.on === 29 && l.shown && reach(l, 5), JSON.stringify(l));
  }
  const scroll0 = l.scroll, title0 = await node.getAttribute("title");
  await appearance(t, ["setLexiconPreference", "standard"]); await t.wait(300);
  l = await look();
  const title = await node.getAttribute("title");
  check("tab strip: another lexicon changes the state's word on the same node, nothing moves", /STANDBY/.test(title0) && /IDLE/.test(title) && title.includes("long chat name 31") && l.scroll === scroll0 && await node.evaluate((n) => n.isConnected), `${title0} → ${title}, ${scroll0} → ${l.scroll}`);

  // A manual scroll stays through refreshes that change no tab; a change of the room ends it.
  await wheel(-3000);
  const scrolled = (await look()).scroll;
  await announce(); await status(9, "working"); await status(31, "working");
  l = await look();
  check("tab strip: a manual scroll stays through refreshes and changes of state", scrolled < scroll0 && l.scroll === scrolled && !l.shown, JSON.stringify({ scroll0, scrolled, l }));
  await resize(1300);
  check("tab strip: a new width brings the tab back", (await look()).shown);
  await resize(1440);

  // (A name is cut at 236px, so one alone adds little.)
  // What is before the shown tab, and its own type, may grow while the strip keeps its width:
  // only the names and the tab's own size tell.
  const beside = async () => { await t.wait(300); const x = await look(); return { on: x.on, count: x.count, room: x.room, scroll: x.scroll, shown: x.shown }; };
  await wheel(-20000); await p.click(tab(20)); await t.wait(300);
  await wheel(-20000); await resize(1300); await resize(1440); // now at the strip's right edge
  const calm = await beside();
  await p.evaluate(() => { for (const i of [2, 4, 5, 6, 7]) window.__deckTrial.tabs[i].label += " renamed to something longer"; }); await announce();
  const renamed = await beside();
  check("tab strip: tabs renamed on the left do not push the shown one out", calm.shown && renamed.shown && renamed.room === calm.room && renamed.scroll > calm.scroll + 50, JSON.stringify([calm, renamed]));
  await p.evaluate(() => {
    const T = window.__deckTrial, at = { workspace_id: "w1", tab_id: "w1:tleft", focused: false, agent_status: "idle" };
    T.tabs.splice(1, 0, { ...at, number: 2, label: "a tab added on the left", pane_count: 1 });
    T.panes.push({ ...at, pane_id: "w1:pleft", terminal_id: "tleft", cwd: "C:\\Temp\\scratch", agent: "deck-claude" });
  }); await announce();
  const added = await beside();
  check("tab strip: a tab added on the left does not push the shown one out", added.count === 31 && added.on === 21 && added.shown && added.room === calm.room && added.scroll > renamed.scroll + 50, JSON.stringify([renamed, added]));
  await p.evaluate(() => { const T = window.__deckTrial; for (const k of ["tabs", "panes"]) T[k].splice(0, T[k].length, ...T[k].filter((x) => x.tab_id !== "w1:tleft")); }); await announce();
  const before = await beside();
  await p.addStyleTag({ content: ".tab-list .tab{letter-spacing:4px!important}" }).then((s) => s.evaluate((n) => { n.id = "wide-type"; }));
  const grown = await beside();
  check("tab strip: tabs that grow in a strip of the same width keep the shown one in view", grown.shown && grown.room === before.room && grown.scroll > before.scroll + 50, JSON.stringify([before, grown]));
  await p.evaluate(() => document.getElementById("wide-type").remove());

  // The state's mark has one width, whatever the theme's font makes of the glyphs.
  for (const theme of ["zen", "classic", "netrunner"]) {
    await appearance(t, ["setThemePreference", theme]); await t.wait(300);
    const widths = {};
    for (const s of ["idle", "working", "blocked"]) {
      await status(12, s);
      widths[s] = await p.locator(tab(10)).evaluate((n) => [n.querySelector("[data-icon]").dataset.icon, n.getBoundingClientRect().width]);
    }
    const w = Object.values(widths);
    check(`tab strip: ${theme}: a tab is as wide in every state`, new Set(w.map((x) => x[0])).size === 3 && w.every((x) => Math.abs(x[1] - w[0][1]) < 0.01), JSON.stringify(widths));
  }
  await status(12, "idle");
  if (await t.live(".nav-offer")) {
    await p.focus(".nav-offer .x"); await p.keyboard.press("Enter"); await t.wait(300);
    l = await look();
    check("tab strip: an offer dismissed from the keyboard leaves the focus on the shown tab", !(await t.live(".nav-offer")) && l.at === l.on, JSON.stringify(l));
  } else check("tab strip: an offer is there to dismiss from the keyboard", false);
  await p.click(tab(29)); await t.wait(300);

  // Keyboard.
  await p.focus(".tab-list .tab.on");
  await p.keyboard.press("ArrowRight"); const first = await look();
  await p.keyboard.press("End"); await p.keyboard.press("ArrowLeft"); await p.keyboard.press("ArrowLeft"); await t.wait(100);
  l = await look();
  check("tab strip: the arrows move the focus, in view, and open nothing", first.at === 0 && first.atShown && l.at === 27 && l.atShown && l.on === 29 && l.stops === 1, JSON.stringify([first, l]));
  await status(10, "working");
  check("tab strip: the focus stays through a refresh", (await look()).at === 27);
  await p.keyboard.press("Enter"); await t.wait(300);
  const entered = await look();
  await p.keyboard.press("Home"); await p.keyboard.press("Space"); await t.wait(300);
  l = await look();
  check("tab strip: Enter and Space open the focused tab", entered.on === 27 && l.on === 0 && l.shown, JSON.stringify([entered.on, l.on]));
  await p.keyboard.press("ArrowRight"); await p.keyboard.press("Shift+F10"); await t.wait(300);
  const open = await t.live(".menu");
  await p.keyboard.press("Space"); await p.keyboard.press("End"); await t.wait(200);
  l = await look();
  check("tab strip: the tab's menu opens from the keyboard and has the keys", open === 1 && l.on === 0 && l.at === 1, JSON.stringify([open, l]));
  await p.keyboard.press("Escape"); await t.wait(300);
  check("tab strip: closing the menu leaves the focus on the tab", (await t.live(".menu")) === 0 && (await look()).at === 1);
  await p.evaluate(() => { const T = window.__deckTrial; for (const k of ["tabs", "panes", "agents"]) T[k].splice(0, T[k].length, ...T[k].filter((x) => x.tab_id !== "w1:t3")); });
  await announce();
  l = await look();
  check("tab strip: when the focused tab is closed the one beside it has the focus", l.count === 29 && l.at === 1 && l.on === 0, JSON.stringify(l));

  // + once per press, held or not.
  await p.keyboard.press("Tab");
  const plus = await t.focusedIn(".tab.add");
  await p.keyboard.down("Enter"); for (let i = 0; i < 5; i++) await p.keyboard.down("Enter"); await p.keyboard.up("Enter"); await t.wait(600);
  l = await look();
  check("tab strip: a held Enter on + opens one tab, shown and in view", plus && l.count === 30 && l.on === 29 && l.shown, JSON.stringify(l));
  await p.click(".tab.add"); await t.wait(600);
  await p.keyboard.press("Space"); await t.wait(400);
  l = await look();
  check("tab strip: a click on + opens one tab and leaves no focus to press it again", l.count === 31 && l.on === 30 && l.shown, JSON.stringify(l));

  // Wider than the strip: its start, and the whole name in the title.
  const long = "a very long name ".repeat(12).trim();
  await p.evaluate((label) => { window.__deckTrial.tabs[4].label = label; }, long); await announce();
  await wheel(-20000);
  await p.click(tab(4), { position: { x: 30, y: 15 } }); await t.wait(400);
  l = await look();
  check("tab strip: a tab wider than the strip shows its start; its title and name are whole", l.on === 4 && l.shown && !l.atShown && (await p.getAttribute(tab(4), "title")).includes(long) && (await p.getAttribute(tab(4), "aria-label")).includes(long), JSON.stringify(l));

  const calls = await p.evaluate(() => window.__ro.calls);
  await resize(1100);
  const after = await p.evaluate(() => window.__ro.calls);
  await t.wait(700);
  const ro = await p.evaluate(() => window.__ro);
  check("tab strip: one resize settles in a few observer calls, without a loop", after > calls && after - calls <= 6 && ro.calls === after && ro.errors.length === 0, JSON.stringify({ calls, after, ro }));
});

// Answering a message of the chat itself (#145): the quote goes to that chat only, once, and is never lost.
const line = (type, uuid, text, min, o = {}) => JSON.stringify({ type, uuid, timestamp: `2026-12-01T10:0${min}:00.000Z`, message: type === "user" ? { content: text } : { id: `m-${uuid}`, content: [{ type: "text", text }] }, ...o });
const TALK = [line("user", "u1", "Plan A or B?", 0), line("assistant", "a1", "Take plan A.", 1), line("user", "u2", "Plan A or B?", 2), line("assistant", "a2", "Take plan A.", 3)];
const talk = (lines, query = "") => ({ storage: CHAT, query, init: { content: `window.__deckTranscript = ${JSON.stringify(lines)};` } });
const INPUT = ".chat-row textarea", BAR = "#chat-reply";
const replyTo = async (t, n) => { await t.page.locator(".msg:not(.pending) .msg-reply").nth(n).click(); await t.settle(); };
const sent = (t) => t.page.evaluate(() => window.__deckSent ?? []);
const typeIn = async (t, text) => { await t.page.click(INPUT); await t.page.keyboard.type(text); await t.settle(); };

await run("reply-own", talk(TALK), async (t) => {
  const box = () => t.page.evaluate(() => { const l = document.querySelector(".chat-log"); return [l.scrollHeight, ...[...l.children].flatMap((m) => [m.offsetTop, m.offsetHeight])].join(); });
  // The stand-in's Claude is done talking.
  await t.settle(5000);
  const before = await box();
  await t.page.locator(".msg.agent").first().hover(); await t.settle();
  check("reply: showing the button moves nothing", (await box()) === before);
  await replyTo(t, 2);
  const marked = await t.page.evaluate(() => [...document.querySelectorAll(".chat-log .msg:not(.pending):not(.live)")].map((m) => m.classList.contains("answering")));
  check("reply: of two equal messages the chosen one is marked", JSON.stringify(marked) === "[false,false,true,false]", JSON.stringify(marked));
  check("reply: the input has the focus", await t.focusedIn(INPUT));
  await typeIn(t, "/compact this one"); 
  check("reply: a command is only words in an answer", (await t.live(".slash-pop, .slash-hint")) === 0);
  await t.page.keyboard.press("Enter"); await t.settle();
  const [one] = await sent(t);
  check("reply: quote and words go in one message", one?.method === "send" && one.text.includes("message by=user at=2026-12-01T10:02:00.000Z]") && one.text.endsWith("\n> Plan A or B?\n\n/compact this one"), JSON.stringify(one));
  const card = await t.page.locator(".msg.user.pending").innerText().catch(() => "");
  check("reply: on its way it shows the quote without marks", card.includes("Plan A or B?") && !card.includes("[deck:"), card);
  await typeIn(t, "plain"); await t.page.click(".chat-send"); await t.settle();
  const all = await sent(t);
  check("reply: the next message is an ordinary one", all.length === 2 && all[1].text === "plain" && !(await t.live(BAR)), JSON.stringify(all));
});

await run("reply-cancel", talk(TALK), async (t) => {
  await replyTo(t, 1); await typeIn(t, "words");
  await replyTo(t, 0);
  check("reply: another quote keeps the words", (await t.page.inputValue(INPUT)) === "words" && (await t.page.locator(BAR).innerText()).includes("YOU"));
  await t.page.keyboard.press("Escape"); await t.settle();
  check("reply: Esc drops the quote, not the words", !(await t.live(BAR)) && (await t.page.inputValue(INPUT)) === "words");
  await replyTo(t, 1); await t.page.locator(`${BAR} button`).click(); await t.settle();
  check("reply: so does ×", !(await t.live(BAR)) && (await t.page.inputValue(INPUT)) === "words");
});

await run("reply-edit", talk(TALK), async (t) => {
  await replyTo(t, 1); await typeIn(t, "words");
  await t.page.locator(".msg.user").nth(1).hover(); await t.page.locator(".msg-edit").nth(1).click(); await t.settle();
  check("edit over an answer: the input has the sent message", (await t.page.inputValue(INPUT)) === "Plan A or B?" && !(await t.live(BAR)));
  await replyTo(t, 1);
  check("reply while editing: refused with the reason, the edit stays", (await t.live(".chat-edit .re")) === 1 && !(await t.live(BAR)));
  await t.page.click(INPUT); await t.page.keyboard.press("Escape"); await t.settle();
  check("edit cancelled: words and quote are back", (await t.page.inputValue(INPUT)) === "words" && (await t.live(BAR)) === 1);
});

await run("reply-history", talk([...TALK, line("user", "u3", "[deck:reply-to message by=assistant at=2026-12-01T10:01:00.000Z] The user answers:\n> Take plan A.\n\nyes", 4)]), async (t) => {
  const shown = await t.page.locator(".msg.user").last().innerText();
  check("history: the quote stands apart, without marks", (await t.live(".msg.user .uquote")) === 1 && !shown.includes("[deck:") && /Take plan A\.[\s\S]*yes/.test(shown), shown);
  await replyTo(t, 4); await typeIn(t, "sure"); await t.page.keyboard.press("Enter"); await t.settle();
  check("an answer to an answer quotes that one only", (await sent(t))[0]?.text.endsWith(":\n> yes\n\nsure"), JSON.stringify(await sent(t)));
  await t.page.locator(".msg.user:not(.pending)").nth(2).hover(); await t.page.locator(".msg-edit").nth(2).click(); await t.settle();
  check("edit of an answer: only its words, the quote over the input", (await t.page.inputValue(INPUT)) === "yes" && (await t.live(".chat-edit .eq")) === 1);
  await t.page.keyboard.type("!"); await t.page.keyboard.press("Enter"); await t.settle(12000);
  const last = (await sent(t)).at(-1);
  check("... and goes with its quote once", last?.method === "rewind" && last.text.split("> Take plan A.").length === 2 && last.text.endsWith("\n\nyes!"), JSON.stringify(last));
});

await run("reply-refused", talk(TALK, "?send=refused"), async (t) => {
  await replyTo(t, 1); await typeIn(t, "yes"); await t.page.keyboard.press("Enter"); await t.settle();
  check("not delivered: words and quote are there", (await t.live(".msg.pending.failed .uquote")) === 1);
  await t.page.locator(".msg.pending.failed button").first().click(); await t.settle();
  check("EDIT brings both back", (await t.page.inputValue(INPUT)) === "yes" && (await t.live(BAR)) === 1);
  await t.page.keyboard.press("Enter"); await t.settle();
  const all = await sent(t);
  check("sent again it has the quote once", all.length === 2 && all[0].text === all[1].text && all[1].text.split("> Take").length === 2, JSON.stringify(all));
});

for (const [name, query] of [["reply-unsure", "?send=unsure"], ["reply-older", "?send=unsure&node=older"]]) await run(name, talk(TALK, query), async (t) => {
  await replyTo(t, 1); await typeIn(t, "yes"); await t.page.keyboard.press("Enter"); await t.settle(15000);
  check(`${name}: not confirmed, the quote is kept, nothing goes again by itself`, (await sent(t)).length === 1 && (await t.page.locator(".unsure").innerText()).includes("Take plan A."));
  await t.page.locator(".ui-notice.t-warning:has(.unsure) button").nth(1).click(); await t.settle();
  check(`${name}: EDIT brings words and quote back`, (await t.page.inputValue(INPUT)) === "yes" && (await t.live(BAR)) === 1);
});

const LONG = `${"long text ".repeat(4500)}the end`;
const cut = JSON.stringify({ type: "assistant", uuid: "a9", timestamp: "2026-12-01T10:05:00.000Z", message: { id: "m-a9", content: [{ type: "text", text: { deck_elided: { offset: 77, bytes: LONG.length + 2, kind: "text", head: LONG.slice(0, 512) } } }] } });
await run("reply-elided", talk([...TALK, cut]), async (t) => {
  await t.page.evaluate(() => { window.__deckPart = () => { throw new Error("no link"); }; });
  await replyTo(t, 4); await typeIn(t, "words"); 
  check("long quote: why it could not be loaded", (await t.live(`${BAR} .re`)) === 1);
  await t.page.evaluate(() => { window.__deckPart = () => new Promise((r) => { window.__load = r; }); });
  await t.page.keyboard.press("Enter"); await t.settle();
  await t.page.keyboard.press("Enter"); await t.settle();
  check("long quote: nothing goes while it is loading", (await sent(t)).length === 0 && (await t.page.locator(".chat-send").isDisabled()) && (await t.page.inputValue(INPUT)) === "words");
  await t.page.evaluate((text) => window.__load(text), LONG); await t.settle();
  await t.page.keyboard.press("Enter"); await t.settle();
  const all = await sent(t);
  check("long quote: then it goes whole", all.length === 1 && all[0].text.endsWith(`the end\n\nwords`) && all[0].text.length > LONG.length, String(all[0]?.text.length));
});

await run("reply-session", talk(TALK), async (t) => {
  await replyTo(t, 1); await typeIn(t, "yes");
  await t.page.evaluate(() => window.__deckSession("another")); await t.settle(1500);
  await t.page.click(INPUT); await t.page.keyboard.press("Enter"); await t.settle();
  check("another session in the tab: the answer stays, with the reason", (await sent(t)).length === 0 && (await t.live(`${BAR} .re`)) === 1 && (await t.page.inputValue(INPUT)) === "yes");
  await t.page.locator(`${BAR} button`).click(); await t.settle();
  await t.page.keyboard.press("Enter"); await t.settle();
  check("... without the quote it is an ordinary message", (await sent(t))[0]?.text === "yes");
});

await run("reply-main", { storage: { "deck.selectedPane": "deck-server/try|w1:p3" }, query: "?orchestra=reports" }, async (t) => {
  const names = await t.page.evaluate(() => [...document.querySelectorAll(".chat-log button")].filter((b) => /^↩?\s*REPLY/.test(b.textContent.trim())).map((b) => [b.textContent.replace("↩", "").trim(), b.getAttribute("aria-label")]));
  check("MAIN: its own button and those of its runs are named apart", names.some(([x]) => x === "REPLY TO MAIN") && names.some(([x]) => x === "REPLY") && names.every(([x, n]) => n?.startsWith(`${x}: `)), JSON.stringify(names));
  await t.page.locator(".msg-reply").first().click(); await t.settle();
  await typeIn(t, "to main"); await t.page.keyboard.press("Enter"); await t.settle();
  const [one] = await sent(t);
  check("MAIN: a local answer goes to MAIN only", one?.pane === "w1:p3" && one.text.endsWith("\n\nto main") && (await t.page.evaluate(() => window.__deckReplies.length)) === 0, JSON.stringify(one));
  await t.page.locator('.run-acts button[aria-label="REPLY: Экспорт CSV"]').first().click(); await t.settle();
  await typeIn(t, "to the run");
  // Another chat and back: words and quote are still there, and not in the other one.
  await t.page.locator('.msg:has(button[aria-label="REPLY: Экспорт CSV"]) .run-acts button:has(:text-is("OPEN RUN"))').first().click(); await t.settle();
  const other = [await t.page.inputValue(INPUT), await t.live(BAR)];
  await t.page.locator(".nav-b:has-text(\"BACK\")").click(); await t.settle();
  check("another tab and back: words and quote stay with their chat", JSON.stringify(other) === '["",0]' && (await t.page.inputValue(INPUT)) === "to the run" && (await t.live(BAR)) === 1, JSON.stringify(other));
  await t.page.click(INPUT); await t.page.keyboard.press("Enter"); await t.settle(1500);
  const to = await t.page.evaluate(() => window.__deckReplies);
  check("MAIN: an addressed one goes to that run only", to.length === 1 && to[0].pane === "w1:p4" && (await sent(t)).length === 1, JSON.stringify(to));
});

await run("reply-attached", talk(TALK), async (t) => {
  const attach = async (name) => { await t.page.locator('.chat-input input[type="file"]').setInputFiles({ name, mimeType: "text/plain", buffer: Buffer.from("x") }); await t.settle(); };
  const picture = async () => {
    await t.page.evaluate(() => {
      const d = new DataTransfer(); d.items.add(new File([new Uint8Array([1, 2, 3])], "p.png", { type: "image/png" }));
      document.querySelector(".chat-row textarea").dispatchEvent(new ClipboardEvent("paste", { clipboardData: d, bubbles: true, cancelable: true }));
    });
    await t.settle();
  };
  const has = async () => [await t.page.inputValue(INPUT), await t.live(".chat-pending .pend"), (await t.page.locator(".chat-files:not(.sent) .fn").allTextContents()).join(), await t.live(BAR)].join("|");
  await replyTo(t, 1); await typeIn(t, "words"); await attach("a.txt"); await picture();
  check("answer: words, picture, file and quote are in the input", (await has()) === "words|1|a.txt|1", await has());
  await t.page.locator(".msg.user").nth(1).hover(); await t.page.locator(".msg-edit").nth(1).click(); await t.settle();
  check("edit over an answer: its picture and file wait with it", (await has()) === "Plan A or B?|0||0", await has());
  await t.page.keyboard.press("Escape"); await t.settle();
  check("... and come back with it", (await has()) === "words|1|a.txt|1", await has());
  await t.page.locator(".msg.user").nth(1).hover(); await t.page.locator(".msg-edit").nth(1).click(); await t.settle();
  await t.page.keyboard.press("Enter"); await t.settle(12000);
  const edit = (await sent(t))[0];
  check("... also after the edit went, without them", edit?.method === "rewind" && edit.text === "Plan A or B?" && edit.images.length === 0 && (await has()) === "words|1|a.txt|1", JSON.stringify([edit, await has()]));
  await t.page.click(INPUT); await t.page.keyboard.press("Enter"); await t.settle();
  const one = (await sent(t))[1];
  check("answer: goes with quote, words, picture and file", one?.method === "send" && /\n> Take plan A\.\n\nwords\n\n\[Attached files\]\n- \S+a\.txt$/.test(one.text) && one.images.length === 1 && (await has()) === "|0||0", JSON.stringify([one, await has()]));
});

await run("reply-resend", talk(TALK, "?send=unsure"), async (t) => {
  await replyTo(t, 1); await typeIn(t, "yes"); await t.page.keyboard.press("Enter"); await t.settle(3000);
  await t.page.locator(".ui-notice.t-warning:has(.unsure) button").nth(2).click(); await t.settle();
  const all = await sent(t);
  check("RESEND of an answer: the same message, its quote once", all.length === 2 && all[0].text === all[1].text && all[0].uuid === all[1].uuid && all[1].text.split("> Take plan A.").length === 2 && !(await t.live(".unsure")), JSON.stringify(all));
});

await run("reply-confirmed", talk(TALK, "?send=confirmed"), async (t) => {
  await replyTo(t, 1); await typeIn(t, "yes"); await t.page.keyboard.press("Enter"); await t.settle(400);
  check("the link broke after the server took it: on its way, no RESEND", (await t.live(".msg.pending:not(.failed)")) === 1 && !(await t.live(".unsure")));
  await t.settle(6000);
  const [one] = await sent(t);
  await t.page.evaluate((l) => { window.__deckTranscript.push(l); window.__deckEmit("deck://transcript", { session_id: "fake-session", len: window.__deckTranscript.length }); }, line("user", one.uuid, one.text, 9));
  await t.settle(1500);
  check("... then it stands in the chat once, sent once, with its quote", (await sent(t)).length === 1 && !(await t.live(".msg.pending, .unsure")) && (await t.live(".msg.user .uquote")) === 1 && !(await t.live(BAR)));
});

const answerLong = JSON.stringify({ type: "user", uuid: "u9", timestamp: "2026-12-01T10:06:00.000Z", message: { content: { deck_elided: { offset: 88, bytes: 45_000, kind: "text", head: `[deck:reply-to message by=assistant] The user answers:\n> ${LONG}`.slice(0, 512) } } } });
await run("reply-long-shown", { ...talk([...TALK, answerLong]), init: { content: `window.__deckTranscript = ${JSON.stringify([...TALK, answerLong])}; window.__deckPart = () => ${JSON.stringify(`[deck:reply-to message by=assistant] The user answers:\n> ${LONG}\n\nshort words`)};` } }, async (t) => {
  const s = await t.page.evaluate(() => { const l = document.querySelector(".chat-log"), m = [...l.querySelectorAll(".msg.user")].at(-1); return { text: m.innerText.slice(-20), quote: !!m.querySelector(".uquote"), button: !!m.querySelector(".left-out"), away: !!document.querySelector(".chat-down") }; });
  check("a short answer to a very long message shows without a click, the chat still follows its end", s.text.endsWith("short words") && s.quote && !s.button && !s.away, JSON.stringify(s));
});

await run("reply-keyboard", { storage: CHAT, query: "?history=gap" }, async (t) => {
  await t.settle(7000);
  await t.page.locator(".msg-reply").nth(1).focus(); await t.settle();
  const at = () => t.page.evaluate(() => [document.activeElement?.dataset?.message ?? "", document.querySelectorAll(".chat-log .msg").length]);
  const before = await at();
  await t.page.evaluate(() => { const l = document.querySelector(".chat-log"); l.scrollTop = 200; l.dispatchEvent(new Event("scroll")); l.scrollTop = 0; l.dispatchEvent(new Event("scroll")); });
  await t.settle(1500);
  const after = await at();
  check("older history loads: the focus stays on the same REPLY", !!before[0] && after[0] === before[0] && after[1] > before[1], JSON.stringify([before, after]));
});

await run("reply-closed", { storage: { "deck.selectedPane": "deck-server/try|w1:p3" }, query: "?orchestra=reports" }, async (t) => {
  await t.page.locator('.run-acts button[aria-label="REPLY: Экспорт CSV"]').first().click(); await t.settle();
  await typeIn(t, "to the run");
  await t.page.locator('.run-acts:has(button[aria-label="REPLY: Экспорт CSV"]) button:has(:text-is("CLOSE RUN"))').first().click(); await t.settle(1500);
  await t.page.click(INPUT); await t.page.keyboard.press("Enter"); await t.settle();
  check("MAIN: the run was closed meanwhile: nothing goes anywhere, the answer stays with the reason", (await sent(t)).length === 0 && (await t.page.evaluate(() => window.__deckReplies.length)) === 0 && (await t.live(`${BAR} .re`)) === 1 && (await t.page.inputValue(INPUT)) === "to the run");
});

// COMMS (#237): steps are rows for the keyboard too, a failure says why at once, the head is one line and nothing hides in a narrow window.
await run("chat-steps", { storage: CHAT, query: "?chat=talk" }, async (t) => {
  const p = t.page, ANY = ".chat-log .step.fold";
  await p.locator(ANY).first().focus(); await p.keyboard.press("Enter"); await t.settle(700);
  check("steps: Enter on a group shows its steps, each with its time", (await p.getAttribute(ANY, "aria-expanded")) === "true" && (await t.live(".chat-log .steps .tool .took")) === 4);
  await p.locator(".chat-log .steps .tool-head").first().focus(); await p.keyboard.press("Enter"); await t.settle(700);
  check("steps: Enter on a step shows its input and output", (await t.live(".chat-log .steps .tool-io")) === 2);
  check("steps: a failed one says why while it is folded", (await p.locator(".chat-log .tool.err .tool-why").innerText()).includes("TS2345"));
});
for (const lexicon of ["netrunner", "zen", "classic"]) await run(`chat-head-${lexicon}`, { storage: { ...CHAT, "deck.appearance": JSON.stringify({ v: 1, theme: lexicon, mode: "dark", lexicon }) }, query: "?chat=talk,hold" }, async (t) => {
  await t.page.setViewportSize({ width: 1100, height: 700 }); await t.settle(1500);
  const h = await t.page.evaluate(() => { const th = document.querySelector(".chat .th"), b = th.getBoundingClientRect(), all = [...th.querySelectorAll("button")].map((x) => x.getBoundingClientRect()); return { height: b.height, out: all.filter((x) => x.right > b.right || x.left < b.left || x.width < 24).length, tops: new Set(all.map((x) => Math.round(x.top))).size, names: [...th.querySelectorAll("button")].every((x) => x.getAttribute("aria-label") || x.innerText.trim()) }; });
  check(`chat head at 1100 with the dock open (${lexicon}): one line, every control inside it and named`, h.height <= 34 && !h.out && h.tops === 1 && h.names, JSON.stringify(h));
});
await run("chat-plan-narrow", { storage: CHAT, query: "?chat=talk,plan" }, async (t) => {
  await t.page.setViewportSize({ width: 1100, height: 700 }); await t.settle(1500);
  const h = await t.page.evaluate(() => { const log = document.querySelector(".chat-log"), card = document.querySelector(".chat-menu").getBoundingClientRect(), all = [...document.querySelectorAll(".chat-menu button")].map((x) => x.getBoundingClientRect()); return { n: all.length, out: all.filter((x) => x.right > card.right || x.left < card.left).length, sideways: log.scrollWidth - log.clientWidth }; });
  check("a plan at 1100 with the dock open: every answer inside the card, the log does not scroll sideways", h.n >= 3 && !h.out && h.sideways <= 0, JSON.stringify(h));
});
// Where the keyboard goes when what it stood on is gone (#237).
await run("chat-focus", { storage: CHAT, query: "?chat=talk,question" }, async (t) => {
  const p = t.page, FIELD = ".chat-input";
  await p.locator(".chat-menu .ui-btn", { hasText: "SKIP" }).first().click(); await t.settle(900);
  check("focus: a question is skipped, the keyboard is in the composer", await t.focusedIn(FIELD));
  await p.locator(".chat .th [aria-haspopup]").nth(1).focus(); await p.keyboard.press("Enter"); await t.settle(600);
  const open = await t.live(".model-pop");
  await p.keyboard.press("Escape"); await t.settle(600);
  check("focus: Esc closes the models and gives the keyboard back to their button", open === 1 && (await t.live(".model-pop")) === 0 && (await p.evaluate(() => document.activeElement === document.querySelectorAll(".chat .th [aria-haspopup]")[1])));
  await p.keyboard.press("Enter"); await t.settle(600); await p.locator(".model-pop .slash-it").first().click(); await t.settle(600);
  check("focus: a picked model gives it back too", await p.evaluate(() => document.activeElement === document.querySelectorAll(".chat .th [aria-haspopup]")[1]));
  await p.locator(".side .add[aria-label*=\"NEW RUN\" i]").last().click(); await t.settle(1500);
  check("focus: a new run is written to at once", await t.focusedIn(FIELD));
});
await run("chat-actions-far", { storage: CHAT, query: "?chat=talk" }, async (t) => {
  const p = t.page, width = (i) => p.evaluate((n) => { const b = document.querySelectorAll(".msg-reply")[n].getBoundingClientRect(); return [b.width, b.height, b.x].map((x) => Math.round(x * 100) / 100).join(); }, i);
  const was = await width(1);
  await p.locator(".msg-reply").nth(1).focus(); await t.settle();
  check("actions of a message: drawn when it is come to, in the room that was kept", (await t.live(".msg-reply.is-far")) > 0 && (await p.locator(".msg-reply").nth(1).evaluate((b) => !b.classList.contains("is-far") && !!b.querySelector(".ui-icon") && getComputedStyle(b).opacity === "1")) && (await width(1)) === was, `${was} / ${await width(1)}`);
});

// What an agent wrote or a repository holds is drawn inside its block: it changes nothing around it and leads nowhere (#181).
const PLAIN = "- [x] done\n- [ ] open\n\n| a | b |\n|:-:|--:|\n| 1 | 2 |\n\n```ts\nlet a = 1;\n```\n\n<details><summary>more</summary>words</details>\n\nline one\nline two [link](https://example.com/a \"t\")";
const PLAIN_HTML = '<ul> <li><input checked="" disabled="" type="checkbox"> done</li> <li><input disabled="" type="checkbox"> open</li> </ul> <table> <thead> <tr> <th align="center">a</th> <th align="right">b</th> </tr> </thead> <tbody><tr> <td align="center">1</td> <td align="right">2</td> </tr> </tbody></table> <pre><code class="language-ts">let a = 1; </code></pre> <details><summary>more</summary>words</details> <p>line one<br>line two <a href="https://example.com/a" title="t">link</a></p>';
const HOSTILE = [
  "words", // (A style in front of everything else is dropped by the parser itself.)
  "<style>.titlebar{display:none!important}</style>",
  '<div class="veil" style="position:fixed;inset:0;z-index:9999;background:red">cover</div>',
  '<form action="https://example.com/take"><input name="word"><button class="ui-btn">SIGN IN</button><textarea>t</textarea><select><option>o</option></select></form>',
  '<img usemap="#m" width="40" height="40" alt="pic"><map name="m"><area shape="default" href="https://example.com/area"></map>',
  '<dialog open>window</dialog><div popover="manual">pop</div>',
  '<pre><code class="language-ts veil">let a = 1;</code></pre>',
].join("\n\n");
const htmlOf = (t, sel) => t.page.evaluate((s) => [...document.querySelectorAll(s)].at(-1)?.innerHTML.replace(/\s+/g, " ").trim(), sel);
const around = (sel) => {
  const box = [...document.querySelectorAll(sel)].at(-1), all = [...box.querySelectorAll("*")];
  const bar = document.querySelector(".titlebar").getBoundingClientRect();
  const atTop = document.elementFromPoint(bar.left + bar.width / 2, bar.top + bar.height / 2);
  return { tags: all.map((e) => e.localName).filter((n) => ["style", "form", "button", "textarea", "select", "map", "area", "dialog"].includes(n)), attrs: all.flatMap((e) => ["style", "popover"].filter((a) => e.hasAttribute(a))), classes: all.map((e) => e.className).filter(Boolean), bar: bar.height > 0 && !!atTop?.closest(".titlebar"), at: location.href };
};
const isHeld = (h, url) => !h.tags.length && !h.attrs.length && JSON.stringify(h.classes) === '["language-ts"]' && h.bar && h.at === url;
const inPlace = (script) => ({ content: `window.__deckAnswer = ${script};` });

await run("markdown-chat", talk([line("user", "u1", "show it", 0), line("assistant", "a1", PLAIN, 1)]), async (t) => {
  const box = ".msg.agent:not(.live) .mdtext", at = t.page.url();
  const plain = await htmlOf(t, box);
  check("markdown in the chat: tasks, tables, code, details and links are drawn as before", plain === PLAIN_HTML, plain);
  await t.page.evaluate((l) => { window.__deckTranscript.push(l); window.__deckEmit("deck://transcript", { session_id: "fake-session", len: window.__deckTranscript.length }); }, line("assistant", "a2", HOSTILE, 2));
  await t.settle(1500);
  const h = await t.page.evaluate(around, box);
  check("markdown in the chat: nothing of it leaves its block", isHeld(h, at), JSON.stringify(h));
});

const inLoadout = (text, look) => [{ storage: TERM, init: inPlace(`(cmd) => cmd === "harness_read" ? ${JSON.stringify(text)} : undefined`) }, async (t) => {
  const at = t.page.url();
  await t.page.click('.titlebar .vtab:has-text("LOADOUT")'); await t.settle();
  await t.page.click('.hf:has-text("deploy")'); await t.settle();
  await look(t, at);
}];
await run("markdown-loadout-ordinary", ...inLoadout(PLAIN, async (t) => { const got = await htmlOf(t, ".hmd"); check("markdown in LOADOUT: drawn as in the chat", got === PLAIN_HTML, got); }));
await run("markdown-loadout-hostile", ...inLoadout(HOSTILE, async (t, at) => {
  const h = await t.page.evaluate(around, ".hmd");
  check("markdown in LOADOUT: nothing of a file leaves its block", isHeld(h, at), JSON.stringify(h));
}));

// One chat component serves every tab: what ends late belongs to the chat it began in (#192).
/** Page-side: the calls `hold` names wait for `window.__free(value | Error)`; every key and text sent is noted. */
const holding = (hold, more = "") => inPlace(`(() => {
  const held = [], sent = window.__keys = [], hold = ${hold};
  window.__held = held; window.__hold = true;
  window.__free = (v) => { const h = held.shift(); if (v instanceof Error) h.fail(v); else h.done(v); };
  ${more}
  return (cmd, args) => {
    if (/send_(keys|text)$/.test(cmd)) sent.push([args.paneId, ...(args.keys ?? [args.text])].join(" "));
    if (window.__hold && hold(cmd, args)) return new Promise((done, fail) => held.push({ cmd, args, done, fail }));
    return typeof other === "function" ? other(cmd, args) : undefined;
  };
})()`);
const free = async (t, js) => { await t.page.evaluate(js); await t.settle(); };
/** Two Claude CLIs of the user's Herdr, both with a menu open. */
const CLIS = `
  const pane = (n) => ({ pane_id: "w1:p" + n, terminal_id: "t" + n, workspace_id: "w1", tab_id: "w1:t" + n, focused: n === 1, cwd: "/work", agent: "claude", agent_status: "blocked", agent_session: { kind: "id", value: "cli-" + n } });
  const tree = { workspaces: [{ workspace_id: "w1", number: 1, label: "one", focused: true, pane_count: 2, tab_count: 2, active_tab_id: "w1:t1", agent_status: "blocked" }],
    tabs: [1, 2].map((n) => ({ tab_id: "w1:t" + n, workspace_id: "w1", number: n, label: "cli " + n, focused: n === 1, pane_count: 1, agent_status: "blocked" })), panes: [1, 2].map(pane), agents: [1, 2].map(pane) };
  window.__deckPaneRead = (id) => ({ text: ["Go on with " + id + "?", "❯ 1. Yes", "  2. No", "", "Enter to select · ↑/↓ to navigate · Esc to cancel"].join("\\n"), revision: 1 });
  const other = (cmd, args) => (cmd === "herdr_tree" && args.server === "herdr" ? tree : undefined);`;
const toTab = async (t, name) => { await t.page.evaluate((n) => [...document.querySelectorAll(".tabs .tab")].find((e) => e.innerText.toUpperCase().includes(n)).click(), name); await t.settle(1200); };
const errorsIn = (t) => t.page.evaluate(() => [...document.querySelectorAll(".chat-log .chat-note.err")].map((e) => e.innerText).join("|"));
const pasteImage = (t) => t.page.evaluate((sel) => {
  const data = new DataTransfer(); data.items.add(new File([Uint8Array.from(atob("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="), (c) => c.charCodeAt(0))], "a.png", { type: "image/png" }));
  document.querySelector(sel).dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
}, INPUT);

const KEYS = '(cmd) => cmd === "herdr_pane_send_keys"';
await run("late-choice", { storage: TERM, init: holding(KEYS, CLIS) }, async (t) => {
  await t.settle(1500);
  const options = ".chat-menu .cm-opt, .chat-menu [class*=cm-opt]", keys = () => t.page.evaluate(() => window.__keys.join("|"));
  check("late: the CLI's menu is a card", (await t.page.locator(".chat-menu").innerText()).includes("Go on with w1:p1?"));
  await t.page.locator(options).nth(1).click(); await t.settle();
  await toTab(t, "CLI 2");
  await t.page.evaluate(() => { window.__hold = false; });
  await free(t, () => window.__free(null));
  check("late: the arrows and Enter of one choice go to one chat", (await keys()) === "w1:p1 down|w1:p1 enter", await keys());
  check("... and the other chat's own menu stays", (await t.page.locator(".chat-menu").innerText()).includes("Go on with w1:p2?"));
});

await run("late-cli-paste", { storage: TERM, init: holding(KEYS, CLIS) }, async (t) => {
  await t.settle(1500);
  await pasteImage(t); await t.settle();
  await toTab(t, "CLI 2");
  await free(t, () => window.__free(null));
  const inB = await t.live(".chat-pending .thumb");
  await toTab(t, "CLI 1");
  check("late: an image pasted into a chat that was left stands in its draft, not in the next chat", inB === 0 && (await t.live(".chat-pending .thumb")) === 1, `${inB}`);
  await pasteImage(t); await t.settle();
  await toTab(t, "CLI 2");
  await free(t, () => window.__free(new Error("pipe one is closed")));
  check("late: a failure is not said in the next chat", (await errorsIn(t)) === "", await errorsIn(t));
});

await run("late-cli-send", { storage: TERM, init: holding('(cmd) => cmd === "herdr_pane_send_text"', CLIS) }, async (t) => {
  await t.settle(1500);
  await typeIn(t, "for one"); await t.page.keyboard.press("Enter"); await t.settle();
  await toTab(t, "CLI 2"); await typeIn(t, "for two");
  await free(t, () => window.__free(null));
  const keys = await t.page.evaluate(() => window.__keys.join("|"));
  check("late: a sent text and its Enter go to one chat, the next chat's draft stays", keys === "w1:p1 for one|w1:p1 enter" && (await t.page.inputValue(INPUT)) === "for two", keys);
  await toTab(t, "CLI 1");
  check("... and the sent words are gone from its input", (await t.page.inputValue(INPUT)) === "");
});

await run("late-headless", { storage: { "deck.selectedPane": "deck-server/try|w1:p3" }, query: "?orchestra=1", init: holding('(cmd, a) => cmd === "node_command" && a.method === "set"', `
  const Real = FileReader, late = window.__late = [];
  window.FileReader = class extends Real { readAsDataURL(f) { late.push(() => super.readAsDataURL(f)); } };`) }, async (t) => {
  await t.settle(1500);
  await pasteImage(t); await t.settle();
  await toTab(t, "API");
  await t.page.evaluate(() => window.__late.shift()()); await t.page.waitForTimeout(300); await t.settle();
  const inB = await t.live(".chat-pending .thumb");
  await toTab(t, "LEAD");
  check("late, headless: an image read after the chat was left stands in its draft only", inB === 0 && (await t.live(".chat-pending .thumb")) === 1, `${inB}`);
  await t.page.click('.term.chat .th button:has-text("MANUAL")'); await t.settle();
  await t.page.locator(".mode-pop .slash-it").nth(1).click(); await t.settle();
  await toTab(t, "API");
  const held = await t.page.evaluate(() => window.__held.length);
  await free(t, () => window.__free(new Error("refused for lead")));
  check("late, headless: a refused mode is not said in the next chat", held === 1 && (await errorsIn(t)) === "", `${held} ${await errorsIn(t)}`);
});

await run("late-stop", { storage: { "deck.selectedPane": "deck-server/try|w1:p3" }, query: "?orchestra=reports", init: holding('(cmd, a) => cmd === "agent_call" && a.method === "run_close"') }, async (t) => {
  await t.settle(1500);
  const close = '.run-acts button:has(:text-is("CLOSE RUN"))', ask = ".dlgbox", tabs = await t.page.locator(".tabs .tab:not(.add)").allInnerTexts();
  const lead = await t.page.locator(".tabs .tab.on, .tabs .tab.sel, .tabs .tab[aria-selected=true]").first().innerText();
  const next = tabs.find((x) => x !== lead).toUpperCase();
  await t.page.locator(close).first().click(); await t.settle();
  await toTab(t, next);
  await free(t, () => window.__free({ state: "working", title: "a run" }));
  check("late: the question to stop a run is not asked in another chat", (await t.live(ask)) === 0);
  await toTab(t, lead.toUpperCase());
  await t.page.locator(close).first().click(); await t.settle();
  await free(t, () => window.__free({ state: "working", title: "a run" }));
  const asked = await t.live(ask);
  await toTab(t, next);
  check("late: an open question to stop a run closes with its chat", asked === 1 && (await t.live(ask)) === 0, `${asked}`);
});

await run("daemons-while-writing", { storage: CHAT, init: { content: `{
  const values = Object.values; window.__joined = 0;
  Object.values = (o) => { if (o && o["task-1"]?.toolUseId === "call-1") window.__joined++; return values(o); };
}` } }, async (t) => {
  await t.settle(5000);
  const joined = () => t.page.evaluate(() => window.__joined);
  await t.page.evaluate(() => window.__deckSay({ type: "system", subtype: "task_started", task_id: "task-1", tool_use_id: "call-1", description: "look around", subagent_type: "Explore" }));
  await t.settle();
  const once = await joined();
  await t.page.evaluate(() => { for (const text of "one two three four five six".split(" ")) window.__deckSay({ type: "stream_event", event: { type: "content_block_delta", delta: { type: "text_delta", text } } }); });
  await t.settle();
  const after = await joined();
  await t.page.evaluate(() => window.__deckSay({ type: "system", subtype: "task_progress", task_id: "task-1", last_tool_name: "Read" }));
  await t.settle();
  check("DAEMONS: made anew when a task moves, not at every piece of an answer", once > 0 && after === once && (await joined()) > after, JSON.stringify([once, after, await joined()]));
});

// TELEMETRY (#153, #212) on its demo week: 24.80M on four nodes; two days of it are 6.80M.
const TELE = { storage: { "deck.view": "telemetry" }, query: "?telemetry=nodes" };
const TOTAL = ".tm-sum b", COL = ".uc-col[tabindex='0']";
const twoDays = async (t) => {
  await t.page.click(".tm-range"); await t.settle();
  for (const day of ["2026-01-05", "2026-01-06"]) await t.page.click(`[data-day="${day}"]`);
};

await run("telemetry-keyboard", TELE, async (t) => {
  const on = () => t.page.evaluate(() => [...document.querySelectorAll(".uc-col")].indexOf(document.activeElement));
  const press = async (key) => { await t.page.keyboard.press(key); await t.settle(200); };
  const until = async (sel) => { for (let i = 0; i < 40 && !await t.focusedIn(sel); i++) await t.page.keyboard.press("Tab"); await t.settle(200); return t.focusedIn(sel); };
  await t.page.focus(".tm-pick button");
  check("telemetry: Tab goes from the metric over the period and the groups to the chart", await until(".tm-range") && await until(".tm-by .tm-pick") && await until(COL));
  check("telemetry: the chart is one stop and shows its callout", (await t.live(COL)) === 1 && (await t.live(".uc-call")) === 1);
  const walked = [];
  for (const key of ["End", "ArrowRight", "ArrowLeft", "Home", "ArrowLeft", "ArrowRight"]) { await press(key); walked.push(await on()); }
  check("telemetry: arrows, Home and End walk the columns and stop at the ends", walked.join() === "6,6,5,0,0,1", walked.join());
  await press("Escape");
  check("telemetry: Esc closes the callout and leaves the focus", (await t.live(".uc-call")) === 0 && (await on()) === 1 && (await t.live(".telemetry")) === 1);
  check("telemetry: the next Tab is the first row", await until(".tm-table .tm-open"));
  await press("Enter");
  check("telemetry: Enter opens a row and the focus stays on it", (await t.page.locator(".tm-open").first().getAttribute("aria-expanded")) === "true" && (await t.live(".tm-row.sub")) > 0 && await t.focusedIn(".tm-open"));
  await press("Enter");
  check("telemetry: and closes it", (await t.live(".tm-row.sub")) === 0);
  await t.page.focus(".tm-range"); await press("Enter");
  check("telemetry: the period opens on its last day", await t.focusedIn('[data-day="2026-01-15"]'));
  await press("Escape");
  check("telemetry: Esc closes the period and gives the focus back", (await t.live(".tm-cal")) === 0 && await t.focusedIn(".tm-range"));
});

// The calendar of the period (#263): nothing is asked and nothing changes before its second press.
await run("telemetry-calendar", { ...TELE, fixedTime: Date.UTC(2026, 11, 27, 12) }, async (t) => {
  const DAY = (d) => `[data-day="${d}"]`, button = async () => (await t.page.textContent(".tm-range")).trim();
  const press = async (key) => { await t.page.keyboard.press(key); await t.settle(150); };
  const click = async (sel, o) => { await t.page.click(sel, o); await t.settle(150); };
  const asked = () => t.page.evaluate(() => JSON.stringify(window.__deckUsage));
  const marked = () => t.page.evaluate(() => { const d = [...document.querySelectorAll(".tm-cal [aria-selected=true] [data-day]")].map((e) => e.dataset.day); return `${d[0]} ${d[d.length - 1]} ${d.length}`; });
  const open = () => t.live(".tm-cal"), was = await button(), asks = await asked();
  const size = await t.page.locator(".tm-range").boundingBox();
  for (const [what, x] of [["the date", 12], ["the arrow", size.width - 10]]) {
    await click(".tm-range", { position: { x, y: size.height / 2 } });
    check(`calendar: a click on ${what} opens it with the period there is`, (await marked()) === "2026-12-21 2026-12-27 7" && (await t.live(".tm-month")) === 2, await marked());
    if (x === 12) await click(".tm-range");
  }
  await click(DAY("2026-12-10"));
  await t.page.hover(DAY("2026-12-04")); await t.settle(150);
  check("calendar: after the first press the pointer shows the period, turned round too", (await marked()) === "2026-12-04 2026-12-10 7", await marked());
  await t.page.hover(DAY("2026-12-30"), { force: true }); await t.settle(150);
  check("calendar: a day after today is no end, and says why", (await marked()) === "2026-12-10 2026-12-10 1" && !!(await t.page.getAttribute(DAY("2026-12-30"), "title")) && (await t.live(".tm-cal-ft .on")) === 1, await marked());
  await t.page.click(DAY("2026-12-30"), { force: true }); await t.settle(150);
  check("calendar: pressed, it takes nothing", (await open()) === 1 && (await button()) === was);
  await press("Escape");
  check("calendar: Esc drops what was begun and gives the focus back", (await open()) === 0 && await t.focusedIn(".tm-range") && (await button()) === was);
  await click(".tm-range");
  check("calendar: opened again, it has the period there is", (await marked()) === "2026-12-21 2026-12-27 7", await marked());
  await click(DAY("2026-12-10"));
  await click(TOTAL);
  check("calendar: a press outside drops it", (await open()) === 0 && (await button()) === was);
  check("calendar: until then no node was asked", (await asked()) === asks);
  await t.page.focus(".tm-range");
  for (const k of ["Enter", "Home", "ArrowUp", "Enter", "PageUp", "ArrowRight"]) await press(k);
  check("calendar: the keys walk days, weeks and months and show the period", (await marked()) === "2026-11-15 2026-12-14 30" && await t.focusedIn(DAY("2026-11-15")), await marked());
  check("calendar: Tab stops at one day", (await t.live(".tm-cal [data-day][tabindex='0']")) === 1);
  await press("Enter");
  check("calendar: the second Enter takes it, in order, and gives the focus back", (await open()) === 0 && await t.focusedIn(".tm-range") && /15 NOV . 14 DEC 2026/.test(await button()) && (await asked()) !== asks, await button());
  await click(".tm-range"); await click(DAY("2026-12-20")); await click(DAY("2026-12-20"));
  check("calendar: the same day twice is one day", /^20 DEC 2026/.test(await button()) && (await open()) === 0, await button());
  await click(".tm-range");
  for (let i = 0; i < 14; i++) await t.page.click(".tm-back");
  await click(DAY("2025-10-10"));
  for (let i = 0; i < 13; i++) await t.page.click(".tm-on");
  const far = await t.page.evaluate(() => [...document.querySelectorAll(".tm-cal [data-day]")].filter((e) => e.getAttribute("aria-disabled") !== "true").map((e) => e.dataset.day).pop());
  check("calendar: 400 days from the first and no further", far === "2026-11-13", far);
  check("calendar: paging keeps the focus on its arrow", await t.focusedIn(".tm-on"));
  await press("Escape");
  // 1100 px at 125%, and one month where two have no room.
  for (const [width, height, months] of [[1100, 700, 2], [880, 560, 2], [540, 560, 1]]) {
    await t.page.setViewportSize({ width, height }); await t.settle();
    await click(".tm-range"); await t.settle();
    const cut = await t.page.evaluate(() => { const a = document.querySelector(".tm-cal").getBoundingClientRect(), b = document.querySelector(".telemetry").getBoundingClientRect(); return [a.left - b.left, a.top - b.top, b.right - a.right, b.bottom - a.bottom].map(Math.round); });
    check(`calendar: whole in a window of ${width} x ${height}, months: ${months}`, cut.every((n) => n >= 0) && (await t.live(".tm-month")) === months, cut.join());
    await press("Escape");
  }
});

await run("telemetry-slow", { ...TELE, query: "?telemetry=nodes,slow" }, async (t) => {
  const total = async () => (await t.page.textContent(TOTAL)).trim(), days = async () => (await t.page.locator(".tm-sum .ui-region-m").innerText()).trim();
  check("telemetry, slow: nothing is told before the first answer", (await total()) === "\u2026" && (await t.live(".uc-col")) === 0, await total());
  await t.settle(1000);
  check("telemetry, slow: the first node's figures with \u2265, the others are named as waited for", (await total()) === "\u2265 12.40M" && /node-b, node-c, node-d/.test(await t.page.textContent(".tm-gaps")), await total());
  await t.settle(3000);
  check("telemetry, slow: all four", (await total()) === "24.80M", await total());
  await twoDays(t); await t.settle(1500);
  check("telemetry: the second day takes the period and gives the focus back", (await t.live(".tm-cal")) === 0 && await t.focusedIn(".tm-range"));
  check("telemetry, slow: a new period leaves the old figures, marked and with their own days", (await total()) === "24.80M" && /^7 /.test(await days()) && (await t.live(".tm-body.stale")) === 1 && (await t.live(".uc-col")) === 7, `${await total()} ${await days()}`);
  await t.settle(2000);
  check("telemetry, slow: its first answer replaces them whole, no period is mixed", (await total()) === "\u2265 3.40M" && /^2 /.test(await days()) && (await t.live(".tm-body.stale")) === 0 && (await t.live(".uc-col")) === 2, `${await total()} ${await days()}`);
  // Away again before the others answered: what they say then is nobody's.
  await t.page.locator(".tm-when button").first().click(); await t.settle(1200);
  check("telemetry, slow: a late answer of a period that was left changes nothing", (await total()) === "\u2265 3.40M" && (await t.live(".tm-body.stale")) === 1, await total());
  await t.settle(6000);
  check("telemetry, slow: in the end the last period, whole", (await total()) === "6.80M" && (await t.live(".tm-body.stale")) === 0 && (await t.page.getAttribute(".telemetry", "aria-busy")) !== "true", await total());
});

await run("telemetry-narrow", { ...TELE, query: "?telemetry=nodes,many,partial", size: { width: 1100, height: 700 } }, async (t) => {
  await t.page.locator(".tm-by .tm-pick button").nth(3).click(); await t.settle();
  const out = await t.page.evaluate(() => {
    const view = document.querySelector(".telemetry"), right = view.getBoundingClientRect().right;
    const past = [...view.querySelectorAll("button, .tm-row > span, .uc-col")].filter((e) => e.getBoundingClientRect().right > right + 1).length;
    const names = [...view.querySelectorAll(".tm-open")];
    return { past, wide: view.scrollWidth - view.clientWidth, names: names.length, titled: names.filter((e) => e.title === e.textContent && e.title.length > 60).length, cut: names.every((e) => e.getBoundingClientRect().right <= e.closest(".tm-row").children[1].getBoundingClientRect().left) };
  });
  check("telemetry, smallest window: nothing stands past its edge", out.past === 0 && out.wide <= 0, JSON.stringify(out));
  check("telemetry, smallest window: long names are cut before the figures and whole in the title", out.names === 30 - 1 && out.titled === out.names && out.cut, JSON.stringify(out));
  const inside = () => t.page.evaluate(() => { const a = document.querySelector(".uc-call").getBoundingClientRect(), b = document.querySelector(".uc").getBoundingClientRect(); return a.left >= b.left && a.right <= b.right && a.top >= b.top && a.bottom <= b.bottom; });
  const seen = [];
  await t.page.keyboard.press("Tab");
  for (const i of [0, 4, 6]) {
    const col = t.page.locator(".uc-col").nth(i);
    await col.focus(); await t.settle(); seen.push(await inside());
    await t.page.keyboard.press("Escape"); await col.hover(); await t.settle(); seen.push(await inside());
  }
  check("telemetry, smallest window: the callout of the first, the highest and the last day is inside the chart, by focus and hover", seen.every(Boolean), seen.join());
  const over = await t.page.evaluate(() => [...document.querySelectorAll(".tm-who")].filter((w) => w.querySelector(".tm-copy") && w.querySelector(".tm-open").getBoundingClientRect().right > w.querySelector(".tm-copy").getBoundingClientRect().left).length);
  check("telemetry, smallest window: no name lies under its copy", over === 0, String(over));
  await t.page.locator(".vtab:has([data-icon='nav.archive'])").click(); await t.settle();
  check("telemetry: ARCHIVES is there beside it and opens", (await t.live(".vtab.on [data-icon='nav.archive']")) === 1 && (await t.live(".telemetry")) === 0 && (await t.live(".arc-q")) > 0);
  await t.page.locator(".vtab:has([data-icon='nav.telemetry'])").click(); await t.settle(1500);
  check("telemetry: and back", (await t.live(".telemetry")) === 1 && /23\.78M/.test(await t.page.textContent(TOTAL)));
});

// The callout (#249) lies over no date, no figure of the axis and not over the chosen column: in the plot, or in one line above it.
for (const [name, kinds] of [["", "nodes"], ["-long", "nodes,huge,partial"]]) await run(`telemetry-callout${name}`, { ...TELE, query: `?telemetry=${kinds}`, size: { width: 1100, height: 700 } }, async (t) => {
  const state = () => t.page.evaluate(() => {
    const box = (e) => e.getBoundingClientRect(), call = document.querySelector(".uc-call"), a = box(call), uc = box(document.querySelector(".uc"));
    const meets = (e) => { const b = box(e); return a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom; };
    const hit = [...document.querySelectorAll(".uc-day > span, .uc-line > span, .uc-col.on .uc-fill, .uc-col.on .uc-mark")].filter(meets).map((e) => e.textContent || e.className);
    const cut = [...call.querySelectorAll(":scope > span, :scope > b, .uc-more > span")].filter((e) => box(e).right > a.right + 0.5 || box(e).bottom > a.bottom + 0.5).map((e) => e.textContent);
    return { hit, cut, out: a.left < uc.left || a.right > uc.right || a.top < uc.top || a.bottom > uc.bottom, line: call.classList.contains("is-line"), w: Math.round(a.width) };
  });
  const bad = [], widths = new Set();
  // The width changes while a callout is open as well.
  for (const width of [1100, 1440, 800, 1100]) {
    await t.page.setViewportSize({ width, height: width === 1440 ? 900 : 700 }); await t.settle();
    for (const i of [0, 4, 6]) for (const by of ["mouse", "keyboard"]) {
      const col = t.page.locator(".uc-col").nth(i);
      if (by === "mouse") await col.hover(); else { await t.page.mouse.move(1, 1); await col.focus(); }
      await t.settle(100);
      const s = await state(); widths.add(s.w);
      if (s.hit.length || s.cut.length || s.out) bad.push({ width, i, by, ...s });
    }
    const s = await state(); if (s.hit.length || s.cut.length || s.out) bad.push({ width, then: 1, ...s });
  }
  check(`telemetry, callout${name}: first, highest and last column at 1100, 1440, 800 and 1100 again, mouse and keyboard: over no label, nothing cut`, !bad.length, JSON.stringify(bad.slice(0, 4)));
  const whole = await t.page.evaluate(() => [...document.querySelectorAll(".uc-fill")].every((e) => Math.abs(e.getBoundingClientRect().height % 9) < 0.01));
  check(`telemetry, callout${name}: the columns stay whole blocks`, whole, [...widths].join());
});

// Bots worth a look (#225): asked for once, only in CONSUMERS; a press leads to the bot's own row and changes nothing.
await run("telemetry-waste", { ...TELE, query: "?telemetry=nodes,bots,waste" }, async (t) => {
  const calls = (method) => t.page.evaluate((m) => (window.__deckUsage ?? []).filter((c) => !m || c.method === m).map((c) => [c.server, c.method, c.params.bot]), method);
  const row = (id) => t.page.locator(`.tm-row[data-id$="${id}"] .tm-open`).first();
  await t.settle(1000);
  check("telemetry, worth a look: nobody is asked before CONSUMERS is open", (await calls("bots")).length === 0 && (await t.live(".tw")) === 0);
  await t.page.locator(".tm-by .tm-pick button").nth(4).click(); await t.settle(1000);
  const once = await calls("bots");
  check("telemetry, worth a look: each node once", once.length === 4 && new Set(once.map(([s]) => s)).size === 4, JSON.stringify(once));
  await t.settle(120_000);
  await t.page.locator(".tm-by .tm-pick button").nth(0).click(); await t.settle(); await t.page.locator(".tm-by .tm-pick button").nth(4).click(); await t.settle(1000);
  check("telemetry, worth a look: no timer asks, nor does coming back to it", (await calls("bots")).length === 4);
  const first = t.page.locator(".tw-item").first(), id = await first.getAttribute("data-bot");
  await first.focus(); await t.page.keyboard.press("Enter"); await t.settle(1000);
  check("telemetry, worth a look: Enter opens that bot's own row and the focus goes with it", (await row(id).getAttribute("aria-expanded")) === "true" && (await t.live(".tm-facts")) === 1 && await row(id).evaluate((e) => e === document.activeElement));
  check("telemetry, worth a look: its details are of that bot", (await calls("bot")).every(([, , b]) => b === id) && (await calls("bot")).length >= 1);
  await first.click(); await t.settle();
  check("telemetry, worth a look: pressed again it stays open", (await row(id).getAttribute("aria-expanded")) === "true");
  // Two of one name on two nodes: each to its own.
  const same = await t.page.evaluate(() => [...document.querySelectorAll(".tw-item")].filter((e) => e.querySelector("b").textContent === "Atlas").map((e) => [e.dataset.bot, e.querySelector(".tw-who small").textContent]));
  for (const [bot] of same) await t.page.locator(`.tw-item[data-bot="${bot}"]`).click().then(() => t.settle(500));
  check("telemetry, worth a look: equal names on two nodes lead to two rows", same.length === 2 && same[0][1] !== same[1][1] && (await Promise.all(same.map(([bot]) => row(bot).getAttribute("aria-expanded")))).every((x) => x === "true"), JSON.stringify(same));
  check("telemetry, worth a look: only usage was asked for, nothing was told to a bot", (await calls()).every(([, m]) => ["report", "bots", "bot", "detail"].includes(m)));
  await t.page.locator(".tm-head > button").last().click(); await t.settle(1000);
  check("telemetry, worth a look: REFRESH asks each node once more", (await calls("bots")).length === 8);
  await t.page.locator(".vtab:has([data-icon='nav.archive'])").click(); await t.settle(120_000);
  check("telemetry, worth a look: closed, it asks nothing", (await calls("bots")).length === 8);
});

await run("telemetry-waste-folded", { ...TELE, query: "?telemetry=nodes,bots,waste,folded" }, async (t) => {
  await t.page.locator(".tm-by .tm-pick button").nth(4).click(); await t.settle(1000);
  const id = await t.page.locator(".tw-item").first().getAttribute("data-bot"), row = `.tm-row[data-id$="${id}"]`;
  const before = await t.live(row);
  await t.page.locator(".tw-item").first().click(); await t.settle(1000);
  check("telemetry, worth a look: a bot that a node counts among its others has its details all the same", before === 0 && (await t.live(row)) > 0 && (await t.live(".tm-facts")) === 1 && await t.focusedIn(`${row} .tm-open`));
});

// System Health inside TELEMETRY (#169): what it asks and when, and that nothing unknown looks well.
const HEALTH = { "deck.view": "telemetry", "deck.telemetry.view": "health", "deck.health.range": "15m" };
const askedOf = (t, cmd) => t.page.evaluate((c) => (window.__deckHealth ?? []).filter((x) => x.cmd === c).length, cmd);
await run("health-asks", { storage: { "deck.view": "telemetry" }, query: "?telemetry=nodes&health=cpu", expect: ".telemetry" }, async (t) => {
  const views = () => askedOf(t, "health_view");
  await t.settle(6000);
  check("health: TELEMETRY opens on the usage and asks for no health", (await t.live(".health")) === 0 && (await views()) === 0, String(await views()));
  await t.page.click('.hs-mode [data-view="health"]'); await t.settle(1000);
  const first = await views();
  check("health: the switch opens it, and keeps the focus", (await t.live(".health .hl-chain")) === 1 && first === 1 && (await t.focusedIn('.hs-mode [data-view="health"]')), String(first));
  await t.settle(10_000);
  const later = await views();
  check("health: asks again every 5 s", later === first + 2, `${first} -> ${later}`);
  await t.page.click('.hs-mode [data-view="usage"]'); await t.settle(12_000);
  check("health: asks nothing once the usage is shown again", (await views()) === later && (await t.live(".health")) === 0, String(await views()));
  await t.page.click('.hs-mode [data-view="health"]'); await t.settle();
  check("health: the choice is kept", (await t.page.evaluate(() => localStorage.getItem("deck.telemetry.view"))) === "health");
});
await run("health-cursor", { storage: HEALTH, query: "?telemetry=nodes&health=cpu", expect: ".hl-chain" }, async (t) => {
  const when = () => t.page.locator(".hl-when").innerText(), latest = await when();
  await t.page.focus(".hl-over"); await t.page.keyboard.press("End"); await t.page.keyboard.press("ArrowLeft"); await t.settle();
  const at = await when();
  check("health: the arrows move one cursor over all charts", at !== latest && (await t.page.locator(".hl-over").getAttribute("aria-valuetext")).startsWith(at), at);
  await t.page.keyboard.press("Escape"); await t.settle();
  check("health: Esc lets it go", (await when()) === latest);
  const box = await t.page.locator(".hl-over").boundingBox();
  await t.page.mouse.move(box.x + box.width / 2, box.y + 80); await t.settle();
  check("health: the pointer moves it too", (await when()) !== latest);
});
await run("health-detail", { storage: HEALTH, query: "?telemetry=nodes&health=cpu", expect: ".hl-chain" }, async (t) => {
  const on = () => t.page.locator(".hl-detail").getAttribute("aria-pressed");
  await t.page.click(".hl-detail"); await t.settle();
  check("health: DETAIL is on and says until when", (await on()) === "true" && /\d\d:05:\d\d/.test(await t.page.locator(".hl-detail").innerText()), await t.page.locator(".hl-detail").innerText());
  await t.settle(303_000);
  check("health: DETAIL ends by itself", (await on()) === "false");
});
await run("health-unknown", { storage: HEALTH, query: "?telemetry=nodes&health=stale", expect: ".hl-chain" }, async (t) => {
  const states = await t.page.locator(".hl-station").evaluateAll((els) => els.map((e) => ["ok", "slow", "bad", "unknown"].find((s) => e.classList.contains(s))));
  check("health: what is not measured now is unknown, never well", states.join() === "ok,unknown,unknown,unknown,ok", states.join());
  check("... and the answer is not green", (await t.live(".hl-answer .hl-verdict .ok")) === 0);
});
await run("health-old", { storage: HEALTH, query: "?telemetry=nodes&health=old", expect: ".health" }, async (t) => {
  await t.settle();
  check("health: a server without it says so", (await t.live(".hl-none")) === 1 && (await t.live(".hl-chain")) === 0);
  await t.page.click('.hs-mode [data-view="usage"]'); await t.settle(2000);
  check("... and the usage still works", (await t.live(".tm-sum")) > 0 && (await t.live(".health")) === 0);
});
await run("health-narrow", { storage: HEALTH, query: "?telemetry=nodes&health=many", expect: ".hl-chain" }, async (t) => {
  await t.page.setViewportSize({ width: 900, height: 840 }); await t.settle(1500);
  const wide = await t.page.evaluate(() => { const h = document.querySelector(".health"); return [h.scrollWidth - h.clientWidth, document.documentElement.scrollWidth - innerWidth]; });
  check("health: nothing sticks out at 900 px", wide.every((x) => x <= 0), wide.join());
  if (process.env.HEALTH_SHOT) await t.page.screenshot({ path: process.env.HEALTH_SHOT });
});

// ↩ MAIN (#258): from every worker one press opens the MAIN it belongs to, and nothing else changes: drafts, folds, search, tabs.
const RUNS = (pane, more = {}) => ({ "deck.runs.view": "orchestrators", "deck.srv.folded": '{"herdr":true}', "deck.selectedPane": `deck-server/try|${pane}`, ...more });
const OPENED = (...ids) => ({ "deck.orchestra.open": JSON.stringify(Object.fromEntries(ids.map((id) => [`card:deck-server/try|${id}`, true]))) });
const shownPane = (t) => t.page.evaluate(() => (localStorage.getItem("deck.selectedPane") ?? "").split("|").pop());
await run("to-main", { storage: RUNS("w3:p2", OPENED("w2:p1", "w8:p1")), query: "?orchestra=runs" }, async (t) => {
  const field = ".chat textarea", back = ".th .to-main", search = ".oc-find";
  check("to main: a nested worker has the way back, by name", /BUILD KEEPER/.test(await t.page.getAttribute(back, "aria-label")) && (await t.page.locator(back).innerText()).includes("MAIN"));
  await t.page.fill(field, "half a thought"); await t.page.fill(search, "build"); await t.settle();
  const tree = () => t.page.evaluate(() => [...document.querySelectorAll(".oc [aria-expanded]")].map((e) => e.getAttribute("aria-expanded")).join());
  const folds = await tree();
  await t.page.focus(back); await t.page.keyboard.press("Enter"); await t.settle();
  check("... Enter leads straight to the MAIN of its group", (await shownPane(t)) === "w2:p1", await shownPane(t));
  check("... and the keyboard is in its chat", await t.focusedIn(".chat"), JSON.stringify(await t.active()));
  check("... a MAIN has no way back", (await t.live(back)) === 0);
  check("... the list and the tab say the same", await t.page.evaluate(() => document.querySelectorAll('.oc [aria-current="true"]').length === 1 && document.querySelectorAll(".oc .cell.cur").length === 0 && /BUILD KEEPER/.test(document.querySelector(".tabs .tab.on, .tabs [aria-selected=true]")?.textContent ?? "")));
  check("... no tab twice", (await t.live(".tabs .tab:not(.add)")) === 4, String(await t.live(".tabs .tab:not(.add)")));
  check("... folds and the search stay", (await tree()) === folds && (await t.page.inputValue(search)) === "build");
  check("... the MAIN's field is its own", (await t.page.inputValue(field)) === "");
  await t.page.click(".oc-card.open .cell >> nth=1"); await t.settle();
  check("... and the draft is still with the worker", (await shownPane(t)) === "w3:p2" && (await t.page.inputValue(field)) === "half a thought", await shownPane(t));
});
await run("to-main-all", { storage: RUNS("w8:p1", OPENED("w2:p1", "w2:p2", "w8:p1")), query: "?orchestra=runs" }, async (t) => {
  const wrong = [], seen = { "w2:p1": 0, "w2:p2": 0, "w8:p1": 0 };
  for (const [card, main] of [[0, "w2:p1"], [1, "w2:p2"], [2, "w8:p1"]]) {
    const cells = t.page.locator(".oc-card.open").nth(card).locator(".cell");
    for (let i = 0, n = await cells.count(); i < n; i++) {
      await cells.nth(i).click(); await t.settle(50);
      await t.page.click(".th .to-main"); await t.settle(50);
      const at = await shownPane(t); seen[main]++;
      if (at !== main) wrong.push(`${main}/${i}: ${at}`);
    }
  }
  check("to main: each of the 60 and of two MAINs with one name comes home", !wrong.length && Object.values(seen).join() === "2,2,60", `${Object.values(seen)} ${wrong.slice(0, 3)}`);
});
await run("to-main-hidden", { storage: RUNS("w3:p1", { "deck.tree.mode": "closed" }), query: "?orchestra=runs", size: { width: 1100, height: 800 } }, async (t) => {
  const fits = await t.page.evaluate(() => { const b = document.querySelector(".to-main"), h = b.closest(".th").getBoundingClientRect(), r = b.getBoundingClientRect(), w = b.querySelector(".ui-tx").getBoundingClientRect(); return w.width > 20 && r.right <= h.right && r.left >= h.left; });
  check("to main: at 1100 px it stands whole with its word", fits);
  await t.page.click(".to-main"); await t.settle();
  check("... and works with RUNS folded", (await shownPane(t)) === "w2:p1");
});
await run("to-main-gone", { storage: RUNS("w3:p2"), query: "?orchestra=runs&gone" }, async (t) => {
  const b = t.page.locator(".to-main");
  check("to main: a closed MAIN is said, not replaced", (await b.getAttribute("aria-disabled")) === "true" && /closed or out of reach/.test(await b.getAttribute("title")));
  await b.click({ force: true }); await t.settle();
  check("... and the press changes nothing", (await shownPane(t)) === "w3:p2");
});
await run("to-main-alone", { storage: RUNS("w2:p3"), query: "?orchestra=runs" }, async (t) => {
  check("to main: a run of its own has none", (await t.live(".to-main")) === 0);
});

await browser.close();
const failed = results.filter((r) => !r.ok);
console.log(`\n${results.length - failed.length}/${results.length} checks passed`);
// A name that no test has, or no check at all, is not a success.
const unknown = [...(only ?? [])].filter((n) => !known.has(n));
if (unknown.length) console.error(`unknown test: ${unknown.join(", ")}`);
process.exit(unknown.length || !results.length ? 2 : failed.length ? 1 : 0);
