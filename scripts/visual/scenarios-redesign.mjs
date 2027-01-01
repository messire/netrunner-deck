/**
 * The screens of the redesign (#232), one scenario a state: what is compared before and after, and the gallery.
 * No text of a lexicon in a selector: the same file serves every theme and lexicon, and the Deck before the redesign.
 *
 *   node scripts/visual/capture.mjs --scenarios scripts/visual/scenarios-redesign.mjs --url http://localhost:PORT --out DIR --dpr 1 --png \
 *     [--size 1100x700] --appearance '{"theme":"zen","mode":"light"}'
 */
export const FIXED_TIME = Date.UTC(2026, 11, 27, 12, 0, 0);
const pane = (n) => `deck-server/try|w1:p${n}`;
const CHAT = { "deck.selectedPane": pane(2) };
const TERM = { "deck.selectedPane": "herdr|w1:p1" };
const STATES = {
  "deck.selectedPane": pane(7), "deck.runs.view": "orchestrators", "deck.orchestra.open": JSON.stringify({ [`card:${pane(3)}`]: true }),
  "deck.bookmarks": JSON.stringify([4, 6, 7].map((n) => ({ pane: pane(n), session: null }))),
};
const MAIN = { ...STATES, "deck.selectedPane": pane(3) };
const BOTS = { "deck.dock": '{"open":"constructs","pinned":{"constructs":true}}' };
const DEMO = { "deck.view": "telemetry" };
const HEALTH = { ...DEMO, "deck.telemetry.view": "health", "deck.health.range": "15m" };
/** LOADOUT, UPLINK, ARCHIVES, TELEMETRY: 2 to 5. */
const view = (n) => ({ click: `.titlebar .vtab:nth-of-type(${n})` });
const config = (n) => [{ press: "Control+," }, { click: `.prefs .pnav a >> nth=${n}` }];
const friday = [{ focus: ".uc-col[tabindex='0']" }, ...Array.from({ length: 4 }, () => ({ press: "ArrowRight" }))];
const S = (name, query = "", storage = {}, steps = [], o = {}) => ({ name, query, storage, steps, ...o });
export const scenarios = [
  // A: runs, two agents, a question, reports to answer, the dock
  S("run-question", "", CHAT, [], { expect: ".ask-q" }),
  S("run-states", "?orchestra=states", STATES),
  S("run-many", "?orchestra=big", { ...TERM, "deck.runs.view": "orchestrators" }),
  S("run-reports", "?orchestra=reports", MAIN),
  S("run-terminal", "?hacks", TERM),
  S("run-tabs", "?tabs=20", CHAT),
  S("run-offline", "?servers=down", TERM),
  S("bots", "?constructs=life,migration", BOTS),
  S("bots-decisions", "?constructs=life", BOTS, [{ click: ".ct-views [role=radio]:nth-child(2)" }]),
  S("bots-call", "?constructs=life", BOTS, [{ click: ".ct-views [role=radio]:nth-child(2)" }, { click: '[data-decision="vps|bot-atlas|H-7"]' }]),
  // B: usage, its columns and detail, health and its loss
  S("usage", "?telemetry=nodes", DEMO, friday),
  S("usage-bot", "?telemetry=nodes,bots", DEMO, [{ click: ".tm-pick >> nth=1 >> button >> nth=4" }, { click: ".tm-open >> nth=0" }]),
  S("health", "?telemetry=nodes&health=cpu", HEALTH),
  S("health-lost", "?telemetry=nodes&health=away", HEALTH),
  // C: loadout, the other screens, settings, what opens over them
  S("loadout", "", {}, [view(2), { click: ".hf >> nth=2" }]),
  S("loadout-many", "?loadout=many", {}, [view(2), { click: ".hf >> nth=9" }]),
  S("loadout-list", "?loadout=many", {}, [view(2)]),
  S("loadout-search", "?loadout=many", {}, [view(2), { fill: ".arc-head .arc-q", value: "review" }]),
  // #260: 120 files, 85 skills, more than 35 tags: the list alone, with a file, folded to its kinds, with the filter open and set.
  S("loadout-full", "?loadout=full", {}, [view(2)]),
  S("loadout-full-tags", "?loadout=full", {}, [view(2), { click: ".tf-open" }, { click: ".tf-list .ui-tag >> nth=1" }, { click: ".tf-list .ui-tag >> nth=9" }]),
  S("loadout-full-chosen", "?loadout=full", {}, [view(2), { click: ".tf-open" }, { click: ".tf-list .ui-tag >> nth=6" }, { click: ".tf-list .ui-tag >> nth=9" }, { click: ".arc-head .ui-region-t" }]),
  S("loadout-full-file", "?loadout=full", {}, [view(2), { click: ".hf-open >> nth=22" }]),
  S("loadout-long", "?loadout=long", {}, [view(2), { click: ".hf-open >> nth=3" }]),
  S("loadout-empty", "?loadout=empty", {}, [view(2)]),
  S("loadout-down", "?loadout=many,down", {}, [view(2), { click: ".hf >> nth=4" }]),
  S("loadout-sync", "?xfer=1", {}, [view(2), { click: ".hs-mode button >> nth=1" }]),
  S("loadout-sync-names", "?xfer=1&names=long", {}, [view(2), { click: ".hs-mode button >> nth=1" }, { click: ".hs-row >> nth=0" }]),
  S("loadout-sync-equal", "?xfer=1&names=equal", {}, [view(2), { click: ".hs-mode button >> nth=1" }, { click: ".hs-row >> nth=0" }]),
  S("loadout-sync-row", "?xfer=1", {}, [view(2), { click: ".hs-mode button >> nth=1" }, { click: ".hs-row >> nth=0" }]),
  S("loadout-roles", "?orch=on", {}, [view(2), { click: ".hs-mode [data-mode=roles]" }, { click: ".cv-row >> nth=0" }]),
  S("loadout-learned", "?orch=on", {}, [view(2), { click: ".hs-mode [data-mode=learned]" }, { click: ".cv-row >> nth=0" }]),
  S("loadout-curator", "?orch=on", {}, [view(2), { click: ".hs-mode [data-mode=curator]" }]),
  S("loadout-roles-long", "?orch=long", {}, [view(2), { click: ".hs-mode [data-mode=roles]" }, { click: ".cv-row >> nth=0" }]),
  S("hacks-icons", "?hacks", { ...TERM, "deck.hacksView": "icons" }),
  S("hacks-text", "?hacks", { ...TERM, "deck.hacksView": "text" }, [{ hover: ".hk.missing .hk-btn >> nth=0" }]),
  S("uplink", "", {}, [view(3)]),
  S("archives", "", {}, [view(4), { click: ".wt-hd.awt >> nth=0" }]),
  S("config-nodes", "?xfer=1", {}, config(0)),
  S("config-vault", "", {}, config(2)),
  S("config-look", "", {}, config(5)),
  S("palette", "", TERM, [{ press: "Control+k" }], { expect: ".palette" }),
  S("menu", "", TERM, [{ rightClick: ".side .wt-hd >> nth=0" }], { expect: ".menu" }),
  S("dialog-repository", "", TERM, [{ click: ":is(.side .tr-btn.repo, .side .row.srv .add) >> nth=0" }], { expect: ".dlgbox" }),
  S("dialog-node", "", {}, [...config(0), { click: ".prefs .ui-btn.v-primary >> nth=-1" }], { expect: ".dlgbox" }),
];
