/**
 * COMMS (#237): every kind of message, step and card of the chat (`?chat=`, src/standin-chat.ts). No text of a lexicon in a
 * selector: the same file serves every theme and lexicon.
 *
 *   node scripts/visual/capture.mjs --scenarios scripts/visual/scenarios-chat.mjs --url http://localhost:PORT --out DIR --dpr 1 --png \
 *     [--size 1100x700] --appearance '{"theme":"zen","mode":"light","lexicon":"zen"}'
 */
export { FIXED_TIME } from "./scenarios.mjs";
const CHAT = { "deck.selectedPane": "deck-server/try|w1:p2" };
const INPUT = ".chat-input textarea";
const S = (name, kinds, steps = [], o = {}) => ({ name: `chat-${name}`, query: `?chat=${kinds}`, storage: CHAT, steps, expect: ".chat-log .msg", ...o });
const top = { eval: 'document.querySelector(".chat-log").scrollTop = 0' };
export const scenarios = [
  S("talk", "talk"),
  S("talk-top", "talk", [top]),
  S("steps", "talk", [{ click: ".chat-log .fold >> nth=0" }, { click: ".chat-log .tool.err .tool-head" }, { scrollIntoView: ".chat-log .fold >> nth=0" }]),
  S("error", "talk", [{ click: ".chat-log .tool.err .tool-head" }, { scrollIntoView: ".chat-log .tool.err" }]),
  S("feed", "feed"),
  S("feed-hover", "feed", [{ hover: ".chat-log .report >> nth=1" }]),
  { name: "chat-report-hover", query: "?orchestra=reports", storage: { "deck.selectedPane": "deck-server/try|w1:p3" }, steps: [{ hover: ".chat-log .report:not(:has(.stays)) >> nth=0" }], expect: ".chat-log .report" },
  S("work", "talk,work", [{ wait: 1500 }]),
  S("hold", "talk,hold", [{ wait: 600 }], { expect: ".chat-menu" }),
  S("question", "feed,question", [{ wait: 600 }, { hover: ".chat-menu .cm-opt >> nth=1" }], { expect: ".chat-menu" }),
  S("plan", "talk,plan", [{ wait: 600 }], { expect: ".chat-menu" }),
  S("reply", "talk", [{ focus: ".msg.agent .msg-reply >> nth=1" }, { press: "Enter" }, { type: "Первая строка ответа" }, { press: "Shift+Enter" }, { type: "и вторая: `npm test`" }], { expect: "#chat-reply" }),
  S("focus", "talk", [{ focus: ".chat-log .tool.err .tool-head" }, { tab: 1 }, { press: "Shift+Tab" }]),
];
