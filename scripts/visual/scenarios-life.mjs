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
const S = (name, kinds, steps = [], o = {}) => ({ name: `life-${name}`, query: `?constructs=${kinds}`, storage: dock(), steps, ...o });
export const scenarios = [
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
  S("rights", "life", [bot("deck-server/try|bot-desk")]),
  S("archive", "life,migration", [view(3)]),
  S("kept", "life", [view(3), { click: '[data-kept="vps|bot-z1"]' }]),
  S("report", "life,migration", [{ click: '.ct-report:has-text("Remote") button' }]),
  S("quiet", "0,down", [view(2)]),
  S("keyboard", "life", [{ focus: ".ct-views [aria-checked=true]" }, { press: "ArrowRight" }, { tab: 1 }]),
];
