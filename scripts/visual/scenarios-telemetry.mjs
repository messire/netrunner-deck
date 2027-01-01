/**
 * TELEMETRY (#153) in the stand-in on its demo week (`?telemetry=`, src/standin-telemetry.ts).
 * No text of a lexicon in a selector: the same file serves every theme and lexicon.
 *
 *   node scripts/visual/capture.mjs --scenarios scripts/visual/scenarios-telemetry.mjs --url http://localhost:PORT --out DIR --dpr 1 \
 *     --appearance '{"theme":"zen","mode":"light"}'
 */
/** The last day of the demo week, 21 – 27 December 2026. */
export const FIXED_TIME = Date.UTC(2026, 11, 27, 12, 0, 0);
const metric = (n) => ({ click: `.tm-pick >> nth=0 >> button >> nth=${n}` });
const group = (n) => ({ click: `.tm-pick >> nth=1 >> button >> nth=${n}` });
const open = (n) => ({ click: `.tm-open >> nth=${n}` });
/** The row of a bot, by the end of its id. */
const bot = (end) => `.tm-row[data-id$="${end}"]`;
const opened = (end) => ({ click: `${bot(end)} .tm-open` });
/** Brings a bot's row to the middle of the window, its summary and lines below it. */
const look = (end) => [{ focus: ".tm-open >> nth=-1" }, { focus: `.tm-row:not(.sub)[data-id$="${end}"] .tm-open` }];
/** Friday's column, by the keyboard. */
const friday = [{ focus: ".uc-col[tabindex='0']" }, ...Array.from({ length: 4 }, () => ({ press: "ArrowRight" }))];
const day = (d) => ({ click: `[data-day="${d}"]` });
/** 1 January 2027: the last seven days are on both sides of the year. */
const NEW_YEAR = { fixedTime: Date.UTC(2027, 0, 1, 12, 0, 0) };
const S = (name, kinds, steps = [], o = {}) => ({ name: `telemetry-${name}`, query: `?telemetry=${kinds}`, storage: { "deck.view": "telemetry" }, steps, ...o });
export const scenarios = [
  S("callout", "nodes", friday),
  // The window of the design, and the smallest Deck has.
  S("window", "nodes", friday, { size: { width: 1440, height: 840 } }),
  S("narrow", "nodes,many,partial", [group(3), open(0)], { size: { width: 1100, height: 700 } }),
  S("usd", "nodes", [metric(1)]),
  S("calls", "nodes", [metric(2)]),
  S("time", "nodes", [metric(3)]),
  S("detail", "nodes", [open(0), open(1), open(2), open(3), open(4)]),
  // The calendar (#263): the period there is, after the first press with the one it would become, and a day too far from the first.
  S("period", "nodes", [{ click: ".tm-range" }]),
  S("period-year", "nodes", [{ click: ".tm-range" }], NEW_YEAR),
  S("period-preview", "nodes", [{ click: ".tm-range" }, day("2026-12-15"), { hover: '[data-day="2026-12-24"]' }], NEW_YEAR),
  S("period-narrow", "nodes", [{ click: ".tm-range" }], { ...NEW_YEAR, size: { width: 540, height: 700 } }),
  // Weeks instead of days; the last column by the keyboard, its callout turned inwards.
  S("long", "nodes", [{ click: ".tm-range" }, ...Array.from({ length: 9 }, () => ({ click: ".tm-back" })), day("2026-02-02"), ...Array.from({ length: 9 }, () => ({ click: ".tm-on" })), { ...day("2026-12-27"), settle: 800 }, { focus: ".uc-col[tabindex='0']" }, { press: "End" }]),
  S("many", "nodes,many", [group(3)]),
  S("partial", "nodes,partial"),
  S("offline", "nodes,offline,old"),
  S("empty", "nodes,empty"),
  S("loading", "nodes,never"),
  S("error", "nodes,fail"),
  // Names (#218): equal ones on two nodes, one bot with two names, a long one, none; the tip and the copy by the keyboard.
  S("names", "nodes,bots", [group(4)]),
  S("names-narrow", "nodes,bots", [group(4), ...look("0aabbcc")], { size: { width: 1100, height: 700 } }),
  S("names-keyboard", "nodes,bots", [group(4), { focus: `${bot("0d4e5f6")} .tm-copy` }, { press: "Shift+Tab" }], { size: { width: 1440, height: 840 } }),
  // What a bot's runs were for (#219).
  S("bot", "nodes,bots", [metric(1), group(4), opened("0a1b2c3"), ...look("0a1b2c3")], { size: { width: 1440, height: 840 } }),
  S("bot-tokens", "nodes,bots", [group(4), opened("0a1b2c3"), opened("weekly")], { size: { width: 1440, height: 1700 } }),
  S("bot-narrow", "nodes,bots,partial", [group(4), opened("0a1b2c3"), ...look("0a1b2c3")], { size: { width: 1100, height: 700 } }),
  // What contrast.mjs measures beside the bot: days without data and a day of nothing, the callout.
  S("late", "nodes,late", friday),
  // Nothing confirmed; the notes begin within the period; a node that is too old.
  S("bot-gaps", "nodes,bots", [metric(1), group(4), opened("0d4e5f6"), opened("0aabbcc"), opened("0ddeeff")], { size: { width: 1440, height: 2700 } }),
  // What its program found of what it reported (#223).
  S("bot-proofs", "nodes,bots", [metric(1), group(4), opened("0778899"), ...look("0778899")], { size: { width: 1100, height: 700 } }),
  // Bots worth a look (#225): the list, the way to a bot, too little data, no signs, nodes that are too old.
  S("waste", "nodes,bots,waste", [group(4), { focus: ".tw-item >> nth=0" }], { size: { width: 1440, height: 1100 }, expect: ".tw-item" }),
  S("waste-narrow", "nodes,bots,waste,partial", [group(4), { focus: ".tw-item >> nth=-1" }], { size: { width: 1100, height: 700 }, expect: ".tw-item" }),
  S("waste-opened", "nodes,bots,waste", [metric(1), group(4), { focus: ".tw-item >> nth=0" }, { press: "Enter" }], { size: { width: 1440, height: 1100 }, expect: ".tm-facts" }),
  S("waste-few", "nodes,bots,few", [group(4)], { size: { width: 1440, height: 1000 }, expect: ".tw-rest" }),
  S("waste-clear", "nodes,bots,clear", [group(4)], { size: { width: 1440, height: 1000 }, expect: ".tw-rest" }),
  S("waste-old", "nodes,bots,oldbots", [group(4)], { size: { width: 1440, height: 1000 }, expect: ".tw-rest" }),
];
