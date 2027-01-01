/**
 * The life of bots (#121) in the stand-in: decisions, queue, what a bot noted, archive, update report (`?constructs=`, src/standin-life.ts).
 * No text of a lexicon in a selector: the same file serves every theme and lexicon.
 *
 *   node scripts/visual/capture.mjs --scenarios scripts/visual/scenarios-life.mjs --url http://localhost:PORT --out DIR --dpr 1 \
 *     --appearance '{"theme":"zen","mode":"light","lexicon":"zen"}'
 */
export { FIXED_TIME } from "./scenarios.mjs";
const dock = (o = {}) => ({ "deck.dock": '{"open":"constructs","pinned":{"constructs":true}}', ...o });
const view = (n) => ({ click: `.ct-views [role=radio]:nth-child(${n})` });
const row = (id) => ({ click: `[data-decision="${id}"]` });
const bot = (id) => ({ click: `[data-bot="${id}"] .ct-main` });
const part = (n) => ({ click: `.ct-box .ui-choice [role=radio]:nth-child(${n})` });
const fold = (n) => ({ click: `[data-view=decisions] .ct-group:nth-of-type(${n}) .ct-gh` });
const advice = (id) => [bot(id), { click: ".ba>summary" }, { wait: 600 }];
/** COMPARE is the first small button of the section, and START the green one of the plan. */
const plan = { click: ".ba>.ct-row:not(:last-child) .ui-btn" };
const S = (name, kinds, steps = [], o = {}) => ({ name: `life-${name}`, query: `?constructs=${kinds}`, storage: dock(), steps, ...o });
/** What a chat started (#239): DAEMONS at work, done and failed. `n`: which of its tabs. */
const task = (id, description, subagent_type, o = {}) => [{ subtype: "task_started", description, subagent_type, prompt: `${description}.`, ...o.start }, ...(o.tool ? [{ subtype: "task_progress", last_tool_name: o.tool, usage: { total_tokens: 48_200, tool_uses: 12, duration_ms: 61_000 } }] : []), ...(o.end ? [{ subtype: "task_notification", ...o.end }] : [])].map((m) => ({ type: "system", task_id: id, ...m }));
const DAEMONS = [
  ...task("t1", "Read how the release notes are made", "Explore", { tool: "Grep" }),
  ...task("t2", "Сравнить две версии разметки панели ботов и записать, что разошлось по высоте строк", "code-reviewer", { tool: "mcp__browser__take_a_screenshot" }),
  ...task("t3", "node /home/me/a-folder-with-a-long-name/another-folder-with-a-long-name/scripts/build-every-system.mjs --all", "general-purpose"),
  ...task("t4", "Count the open questions", "Explore", { end: { status: "completed", summary: "Eleven are open, three of them wait for an answer since Monday.\nThe oldest is from Ann." } }),
  ...task("t5", "Build for the old system", "general-purpose", { end: { status: "failed", summary: "/home/me/app/build/old/compiler: the compiler for it is gone from the image" } }),
  ...task("t6", "Watch the log", "Explore", { end: { status: "stopped", summary: "" } }),
];
const daemons = (name, n, steps = [], o = {}) => ({ name: `daemons-${name}`, query: "", storage: { "deck.selectedPane": "deck-server/try|w1:p2", "deck.dock": '{"open":null}', "deck.chat.daemons": '{"shown":{"deck-server/try|w1:p2":true},"pinned":true}', ...o },
  steps: [{ wait: 1500 }, { eval: `${JSON.stringify(DAEMONS)}.forEach((m) => window.__deckSay(m))` }, { wait: 9000 }, ...(n > 1 ? [{ click: `.ag-tab:nth-child(${n})` }] : []), ...steps] });
export const scenarios = [
  daemons("working", 1, [{ click: ".ag-main >> nth=1" }]),
  daemons("done", 2),
  daemons("failed", 3),
  daemons("dock", 1, [], dock()),
  S("unfolded", "life,migration", [{ click: '[data-bot="vps|bot-atlas"] .ct-fold' }]),
  S("reason", "life", [{ eval: 'window.__deckBots.vps.find((b) => b.id === "bot-4").reason = "The source answered 503 five times in a row: its certificate is out of date, see /srv/log/watcher/errors.log"' }, { wait: 3500 }, { click: '[data-bot="vps|bot-4"] .ct-fold' }]),
  S("many", "many"),
  S("none", "0"),
  S("broken", "broken"),
  S("list", "life,migration"),
  S("decisions", "life", [view(2), fold(1), fold(2)]),
  S("night", "life,night", [view(2)]),
  S("call", "life", [view(2), row("vps|bot-atlas|H-7")]),
  S("question", "life", [view(2), row("vps|bot-atlas|H-8"), { type: "Take --quiet." }]),
  S("later", "life", [view(2), row("vps|bot-atlas|H-7"), { click: ".dc-box .dlga .ui-btn:nth-of-type(2)" }]),
  S("changed", "life", [view(2), row("vps|bot-atlas|H-7"), { eval: '__deckHolds("vps","bot-atlas","H-7",{call:{command:"gh pr merge 12 --merge"}})' }, { wait: 3000 }]),
  S("elsewhere", "life", [view(2), row("vps|bot-atlas|H-7"), { eval: '__deckHolds("vps","bot-atlas","H-7",{state:"declined"})' }, { wait: 3500 }]),
  S("elsewhere-row", "life", [view(2), { eval: '__deckHolds("vps","bot-atlas","H-7",{state:"declined"})' }, { wait: 3500 }]),
  S("down", "life,down", [{ wait: 3000 }, view(2)]),
  S("mixed", "life,mixed", [view(2)]),
  S("equal", "equal", [view(2)]),
  S("equal-open", "equal", [view(2), row("vps|bot-eq|H-1")]),
  S("long", "long", [view(2)]),
  S("long-open", "long", [view(2), row("deck-server/try|bot-long|H-1001")]),
  S("long-list", "long"),
  S("details", "life", [bot("vps|bot-atlas")]),
  S("tasks", "life", [bot("vps|bot-atlas"), part(2)]),
  S("ledger", "life", [bot("vps|bot-atlas"), part(3)]),
  S("wakes", "trial", [bot("vps|bot-1")]),
  S("wakes-again", "trial", [bot("deck-server/try|bot-3")]),
  S("wakes-time", "trial", [bot("vps|bot-7")]),
  S("advice", "advice", advice("vps|bot-20")),
  S("advice-plan", "advice", [...advice("vps|bot-20"), plan, { wait: 600 }, { click: ".ba-examples summary" }, { scrollIntoView: ".ba-plan" }]),
  S("advice-running", "advice", [...advice("vps|bot-20"), plan, { wait: 600 }, { click: ".ba-plan>.ct-row .ui-btn" }, { wait: 3500 }, { scrollIntoView: ".ba-result" }]),
  S("advice-compared", "advice", [...advice("vps|bot-20"), plan, { wait: 600 }, { click: ".ba-plan>.ct-row .ui-btn" }, { wait: 11000 }, { scrollIntoView: ".ba-result" }]),
  S("advice-refused", "advice", [...advice("vps|bot-21"), plan, { wait: 600 }, { scrollIntoView: ".ba-plan" }]),
  S("advice-worse", "advice", [...advice("deck-server/try|bot-22"), { scrollIntoView: ".ba-result" }]),
  S("advice-better", "advice", [...advice("deck-server/try|bot-23"), { scrollIntoView: ".ba-result" }]),
  S("advice-gaps", "advice", advice("deck-server/try|bot-24")),
  S("advice-words", "advice", [...advice("deck-server/try|bot-25"), { scrollIntoView: ".ba" }]),
  S("advice-applied", "advice", [...advice("deck-server/try|bot-23"), { click: ".ba>.ct-row:last-child .ui-btn:first-child" }, { click: ".ba>.ct-row:last-child .ui-btn:first-child" }, { wait: 4500 }, { scrollIntoView: ".ba" }]),
  S("advice-declined", "advice", [...advice("vps|bot-20"), { click: ".ba>.ct-row:last-child .ui-btn:last-child" }, { wait: 1200 }, { scrollIntoView: ".ba" }]),
  S("advice-conflict", "advice", [...advice("vps|bot-20"), { eval: '__deckAdvice("vps","bot-20",(a)=>{a.id="other"})' }, { wait: 3500 }, { scrollIntoView: ".ba" }]),
  S("rights", "life", [bot("deck-server/try|bot-desk")]),
  S("archive", "life,migration", [view(3)]),
  S("kept", "life", [view(3), { click: '[data-kept="vps|bot-z1"]' }]),
  S("report", "life,migration", [{ click: '.ct-report:has-text("Remote") button' }]),
  S("quiet", "0,down", [view(2)]),
  S("keyboard", "life", [{ focus: ".ct-views [aria-checked=true]" }, { press: "ArrowRight" }, { tab: 1 }]),
];
