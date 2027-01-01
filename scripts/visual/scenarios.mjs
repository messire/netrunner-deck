/**
 * Visual-regression scenarios for the browser stand-in (see README.md).
 *
 * A scenario: { name, query?, storage?, load?, steps?, expect? }
 *   query    appended to the base URL, e.g. "?xfer=1" (src/tauri.ts reads ?signin ?servers=0|down|legacy ?remote=1 ?xfer=1 ?update=1|postponed ?rig=old ?orchestra=1|states|big|reports)
 *   storage  localStorage seeded before the app's first script runs (every scenario starts with an empty storage)
 *   load     fake ms to run after navigation (default 2500)
 *   steps    in order; each step is followed by `settle` fake ms (default 600, or `wait` for a pure wait):
 *     { click: sel, position?, modifiers? } { dblclick: sel } { rightClick: sel, position? } { hover: sel, position? }
 *     { focus: sel } { fill: sel, value } { press: "Control+k" } { type: "text" } { tab: n, shift? } { mouse: [x, y] }
 *     { scrollIntoView: sel } { scroll: sel, top } { eval: "js" } { waitFor: sel } { wait: fakeMs }
 *   expect   selector(s) that must be visible at the end, else the scenario fails (and is retried)
 *   Selectors are Playwright selectors (CSS, `text=…`, `:has-text()`); the first match is used.
 *
 * Names are file names: keep them stable, a renamed scenario has no baseline.
 */

/** 2026-01-15 10:00:00 UTC: the fake clock starts (and stays paused) here. */
export const FIXED_TIME = Date.UTC(2026, 0, 15, 10, 0, 0);

const CHAT = { "deck.selectedPane": "deck-server/try|w1:p2" };
const TERM = { "deck.selectedPane": "herdr|w1:p1" };
const SHELL = { "deck.selectedPane": "herdr|w1:p4" };

const openPrefs = { press: "Control+," };
const prefsSection = (label) => [openPrefs, { click: `.prefs .pnav a:has-text("${label}")` }];
const runsHead = '.side .ui-region-hd:has-text("RUNS")';
const identitiesHead = '.side .ui-region-hd:has-text("IDENTITIES")';
const matrixHead = '.side .ui-region-hd:has-text("ACTIVITY MATRIX")';
const vtab = (label) => `.titlebar .vtab:has-text("${label}")`;
/** A tree row's context menu (right-click on the row). */
const treeRow = (label) => `.side .ss:has(.nm:text-is("${label}"))`;
/** RUNS › ORCHESTRATORS with a run in every state, each of them (and a shell) bookmarked, the MAIN's matrix open. */
const trialPane = (n) => `deck-server/try|w1:p${n}`;
const STATES = {
  "deck.selectedPane": trialPane(7), "deck.runs.view": "orchestrators", "deck.orchestra.open": JSON.stringify({ [`card:${trialPane(3)}`]: true }),
  "deck.bookmarks": JSON.stringify([4, 6, 7, 5, 8, 9, 1].map((n) => ({ pane: trialPane(n), session: null }))),
};
/** The trial deck-server's section in RUNS (with ?xfer=1 its spaces are git checkouts: COPY TO / MOVE TO, NEW WORKTREE). */
const trialSec = '.side .srv-sec:has(.row.srv:has-text("DECK-SERVER · TRY"))';

export const scenarios = [
  // ---- DECK: panes -------------------------------------------------------
  { name: "deck-terminal-claude", storage: TERM },
  { name: "deck-terminal-claude-grown", storage: TERM, steps: [{ wait: 16000 }] },
  { name: "deck-terminal-shell", storage: SHELL },
  { name: "deck-terminal-split-tab", storage: { "deck.selectedPane": "herdr|w1:p3" } },
  { name: "deck-terminal-trial-shell", query: "?xfer=1", storage: { "deck.selectedPane": "deck-server/try|w1:p1" } },
  { name: "deck-chat-ask", expect: ".ask-q", storage: CHAT },
  { name: "deck-chat-ask-hover-option", expect: ".ask-q", storage: CHAT, steps: [{ hover: '.chat-log button:has-text("a.txt")' }] },
  { name: "deck-chat-permission", expect: 'button:text-is("ALLOW")', storage: CHAT, steps: [{ click: '.chat-log button:has-text("a.txt")' }, { click: '.chat-log button:has-text("ANSWER")', settle: 2500 }] },
  { name: "deck-chat-done", storage: CHAT, steps: [{ click: '.chat-log button:has-text("a.txt")' }, { click: '.chat-log button:has-text("ANSWER")', settle: 2500 }, { click: '.chat-log button:text-is("ALLOW")', settle: 2500 }] },
  { name: "deck-chat-slash-menu", expect: ".slash-pop", storage: CHAT, steps: [{ click: ".chat-input textarea" }, { type: "/" }] },
  { name: "deck-chat-typed-message", storage: CHAT, steps: [{ click: ".chat-input textarea" }, { type: "a message that is not sent yet" }] },
  { name: "deck-chat-mode-menu", expect: ".model-pop.mode-pop", storage: CHAT, steps: [{ click: '.term.chat .th button:has-text("MANUAL")' }] },
  { name: "deck-chat-model-menu", expect: ".model-pop", storage: CHAT, steps: [{ click: '.term.chat .th button:has-text("CLAUDE-OPUS")' }] },
  { name: "deck-chat-daemons-toggled", storage: CHAT, steps: [{ click: 'button:has-text("DAEMONS")' }] },
  { name: "deck-chat-hover-abort", storage: CHAT, steps: [{ hover: '.term.chat .th button:has-text("ABORT")' }] },
  { name: "deck-chat-signin", expect: '.term.chat :text("SIGN IN")', query: "?signin", storage: CHAT },

  // ---- DECK: sidebar -----------------------------------------------------
  { name: "sidebar-wide", storage: { ...TERM, "deck.sideWidth": "480" } },
  { name: "sidebar-runs-active-mode", storage: TERM, steps: [{ click: runsHead }] },
  { name: "sidebar-runs-folded", storage: TERM, steps: [{ click: runsHead }, { click: runsHead }] },
  { name: "sidebar-identities", storage: CHAT, steps: [{ scrollIntoView: identitiesHead }] },
  { name: "sidebar-identities-micro", storage: CHAT, steps: [{ scrollIntoView: identitiesHead }, { click: identitiesHead }] },
  { name: "sidebar-identities-unmanaged", storage: TERM, steps: [{ scrollIntoView: identitiesHead }] },
  { name: "sidebar-activity-matrix", storage: CHAT, steps: [{ scrollIntoView: matrixHead }] },
  { name: "sidebar-activity-matrix-folded", storage: CHAT, steps: [{ scrollIntoView: matrixHead }, { click: matrixHead }] },
  { name: "sidebar-servers-xfer", query: "?xfer=1", storage: TERM, steps: [{ scrollIntoView: '.side .row.srv:has-text("BUILD-BOX")' }] },
  { name: "sidebar-hover-row", storage: TERM, steps: [{ hover: treeRow("tests") }] },
  { name: "sidebar-tab-expanded", storage: TERM, steps: [{ click: '.side .ss.split:has-text("REVIEW") button.tg' }] },
  { name: "sidebar-identities-no-data", query: "?hotquota=none", storage: CHAT, steps: [{ scrollIntoView: identitiesHead }] },
  { name: "sidebar-row-tip", expect: ".run-tip", storage: TERM, steps: [{ focus: ".side .ss .rn >> nth=1" }, { press: "Shift+Tab" }, { press: "Tab" }] },
  { name: "sidebar-cell-tip", expect: ".run-tip", query: "?orchestra=states", storage: STATES, steps: [{ focus: ".oc-frame .cell >> nth=0" }, { press: "ArrowRight" }] },
  { name: "sidebar-matrix-many", expect: ".cells.is-dense", query: "?orchestra=big", storage: { ...TERM, "deck.runs.view": "orchestrators" }, steps: [{ click: ".oc-chev >> nth=0" }] },
  { name: "sidebar-bookmarks", expect: [".bm-line.sel", ".oc-frame .cells"], query: "?orchestra=states", storage: STATES },
  { name: "sidebar-bookmarks-focus", expect: ".bm-it:focus-visible", query: "?orchestra=states", storage: STATES, steps: [{ focus: ".bm-it >> nth=1" }, { tab: 2 }] },
  { name: "menu-pane", expect: ".menu", storage: TERM, steps: [{ rightClick: treeRow("tests") }] },
  { name: "menu-workspace", expect: ".menu", storage: TERM, steps: [{ rightClick: ".side .wt-hd:has-text('ATLAS')" }] },
  { name: "menu-workspace-hover-danger", expect: ".menu", storage: TERM, steps: [{ rightClick: ".side .wt-hd:has-text('ATLAS')" }, { hover: '.menu >> text="CLOSE SPACE"' }] },
  { name: "menu-workspace-confirm", expect: ".menu-item.armed", storage: TERM, steps: [{ rightClick: ".side .wt-hd:has-text('ATLAS')" }, { click: '.menu >> text="CLOSE SPACE"' }] },
  { name: "menu-workspace-transfer-sub", expect: ".menu.sub", query: "?xfer=1", storage: TERM, steps: [{ rightClick: `${trialSec} .wt-hd >> nth=0` }, { hover: '.menu >> text="COPY TO"' }] },
  { name: "menu-identity", expect: ".menu", storage: CHAT, steps: [{ scrollIntoView: identitiesHead }, { rightClick: ".side .bio:has-text('SPARE')" }] },
  { name: "menu-server-scope", expect: "#srv-menu, .srv-anchor", storage: TERM, steps: [{ click: vtab("NETRUNNER DECK") }] },
  { name: "titlebar-sections-menu", expect: ".section-menu", storage: TERM, size: { width: 700, height: 600 }, steps: [{ click: ".vmore" }] },
  { name: "tabbar-hover", storage: TERM, steps: [{ hover: '.tabs .tab:has-text("TESTS")' }] },

  // ---- overlays ----------------------------------------------------------
  { name: "palette", expect: ".palette", storage: TERM, steps: [{ press: "Control+k" }] },
  { name: "palette-filtered", expect: ".palette", storage: TERM, steps: [{ press: "Control+k" }, { type: "split" }] },
  { name: "palette-arrow-down", expect: ".palette", storage: TERM, steps: [{ press: "Control+k" }, { press: "ArrowDown" }, { press: "ArrowDown" }] },
  { name: "palette-no-match", expect: ".palette", storage: TERM, steps: [{ press: "Control+k" }, { type: "zzzzqqq" }] },
  { name: "accounts-overlay", expect: ".palette", storage: CHAT, steps: [{ press: "F1" }] },
  { name: "dialog-new-tab", expect: ".dlgbox.newtab", storage: TERM, steps: [{ click: '.tabs .tab.add' }] },
  { name: "dialog-open-repository", expect: ".dlgbox.wiz", storage: TERM, steps: [{ click: ".side .row.srv .add >> nth=0" }] },
  { name: "dialog-open-repository-typed", expect: ".dlgbox.wiz", storage: TERM, steps: [{ click: ".side .row.srv .add >> nth=0" }, { type: "https://github.com/o/repo.git" }] },
  { name: "dialog-open-repository-remote", expect: ".dlgbox.wiz", query: "?xfer=1", storage: CHAT, steps: [{ click: '.side .row.srv:has-text("DECK-SERVER") button.add' }] },
  { name: "dialog-open-repository-cloning", expect: ".dlgbox.wiz", query: "?xfer=1", storage: CHAT, steps: [{ click: '.side .row.srv:has-text("DECK-SERVER") button.add' }, { type: "https://github.com/o/repo.git" }, { click: '.dlgbox button:has-text("CLONE")', settle: 1500 }] },
  { name: "dialog-new-worktree", expect: ".dlgbox.wiz", query: "?xfer=1", storage: TERM, steps: [{ click: `${trialSec} .rp-hd .add` }] },
  { name: "dialog-transfer-repo", expect: ".dlgbox.xfer", query: "?xfer=1", storage: TERM, steps: [{ rightClick: `${trialSec} .rp-hd >> nth=0` }, { hover: '.menu >> text="COPY TO"' }, { click: '.menu.sub .menu-item >> nth=0' }] },
  { name: "dialog-rename", expect: ".veil .dlgbox", storage: TERM, steps: [{ rightClick: treeRow("tests") }, { click: '.menu >> text="RENAME"' }] },
  { name: "dialog-transfer-copy", expect: ".dlgbox.xfer", query: "?xfer=1", storage: TERM, steps: [{ rightClick: `${trialSec} .wt-hd >> nth=0` }, { hover: '.menu >> text="COPY TO"' }, { click: '.menu.sub .menu-item >> nth=0' }] },
  { name: "dialog-transfer-move", expect: ".dlgbox.xfer", query: "?xfer=1", storage: TERM, steps: [{ rightClick: `${trialSec} .wt-hd >> nth=0` }, { hover: '.menu >> text="MOVE TO"' }, { click: '.menu.sub .menu-item >> nth=0' }] },
  { name: "dialog-add-identity", expect: ".signin-box", storage: CHAT, steps: [{ scrollIntoView: identitiesHead }, { click: ".side .tr-btn.repo.cy" }] },

  // ---- first run / offline / legacy --------------------------------------
  { name: "first-run", expect: ".first-run", query: "?servers=0" },
  { name: "first-run-hover-establish", expect: ".first-run", query: "?servers=0", steps: [{ hover: '.first-run .row >> nth=0' }] },
  { name: "offline-node", query: "?servers=down", storage: TERM },
  { name: "legacy-servers", query: "?servers=legacy" },

  // ---- QUICKHACKS --------------------------------------------------------
  { name: "quickhacks-collapsed", expect: ".dock-strip", storage: TERM, steps: [{ click: '.dock-tab[data-tab="quickhacks"]' }] },
  { name: "quickhacks-slot-wizard", expect: ".dlgbox.wiz", storage: TERM, steps: [{ click: '.dock-foot button:has-text("SLOT")' }] },
  { name: "quickhacks-execute", expect: ".dlgbox.wiz", storage: TERM, steps: [{ click: '.hk-btn:has-text("/deploy")' }] },
  { name: "quickhacks-hover", storage: TERM, steps: [{ hover: '.hk-btn:has-text("/deploy")' }] },
  { name: "quickhacks-menu", expect: ".menu", query: "?xfer=1", storage: TERM, steps: [{ rightClick: '.hk-btn:has-text("/deploy")' }] },

  // ---- LOADOUT / UPLINK / ARCHIVES ---------------------------------------
  { name: "loadout-catalogue", steps: [{ click: vtab("LOADOUT") }] },
  { name: "loadout-catalogue-item", steps: [{ click: vtab("LOADOUT") }, { click: '.hf:has-text("deploy")' }] },
  { name: "loadout-catalogue-search", steps: [{ click: vtab("LOADOUT") }, { fill: ".arc-q", value: "release" }] },
  { name: "loadout-tag-selected", steps: [{ click: vtab("LOADOUT") }, { click: ".tf-open" }, { click: '.tf-list .ui-tag:has-text("#ops")' }] },
  { name: "loadout-new-group", expect: ".veil .dlgbox", steps: [{ click: vtab("LOADOUT") }, { click: 'button:has-text("GROUP")' }] },
  { name: "loadout-sync", steps: [{ click: vtab("LOADOUT") }, { click: 'button:has-text("SYNC")' }] },
  { name: "loadout-sync-xfer", query: "?xfer=1", steps: [{ click: vtab("LOADOUT") }, { click: 'button:has-text("SYNC")' }] },
  { name: "loadout-sync-pick-all", query: "?xfer=1", steps: [{ click: vtab("LOADOUT") }, { click: 'button:has-text("SYNC")' }, { click: 'button:has-text("SYNC ALL") >> nth=0' }] },
  { name: "loadout-sync-confirm", expect: ".veil .dlgbox", query: "?xfer=1", steps: [{ click: vtab("LOADOUT") }, { click: 'button:has-text("SYNC")' }, { click: 'button:has-text("SYNC ALL") >> nth=0' }, { click: '.arc-head button.v-primary' }] },
  { name: "loadout-personal-menu", expect: ".menu", query: "?xfer=1", steps: [{ click: vtab("LOADOUT") }, { rightClick: '.hf:has-text("deploy")' }] },
  { name: "dialog-harness-transfer", expect: ".dlgbox.xfer", query: "?xfer=1", steps: [{ click: vtab("LOADOUT") }, { rightClick: '.hf:has-text("deploy")' }, { hover: '.menu >> text="COPY TO"' }, { click: '.menu.sub .menu-item >> nth=0' }] },
  { name: "uplink", steps: [{ click: vtab("UPLINK") }] },
  { name: "uplink-hover-row", steps: [{ click: vtab("UPLINK") }, { hover: '.uplink .upd-hd >> nth=0' }] },
  { name: "uplink-filtered-empty", steps: [{ click: vtab("UPLINK") }, { fill: ".arc-q", value: "nothing-matches-this" }] },
  { name: "archives", steps: [{ click: vtab("ARCHIVES") }] },
  { name: "archives-delete-armed", expect: ".ui-btn.is-armed", steps: [{ click: vtab("ARCHIVES") }, { click: 'button:has-text("DELETE REPO") >> nth=0' }] },
  { name: "archives-expanded", steps: [{ click: vtab("ARCHIVES") }, { click: ".wt-hd.awt >> nth=0" }] },
  { name: "archives-hover-restore", steps: [{ click: vtab("ARCHIVES") }, { click: ".wt-hd.awt >> nth=0" }, { hover: 'button:has-text("RESTORE") >> nth=0' }] },
  { name: "archives-run-delete-armed", expect: ".ui-btn.is-armed", steps: [{ click: vtab("ARCHIVES") }, { click: ".wt-hd.awt >> nth=0" }, { click: 'button:has-text("DELETE RUN") >> nth=0' }] },
  { name: "archives-filter-empty", steps: [{ click: vtab("ARCHIVES") }, { fill: ".arc-q", value: "nothing-matches-this" }] },
  { name: "archives-xfer-error", query: "?xfer=1", steps: [{ click: vtab("ARCHIVES") }] },
  { name: "archives-new-group", expect: ".veil .dlgbox", steps: [{ click: vtab("ARCHIVES") }, { click: 'button:has-text("GROUP")' }] },

  // ---- DECK CONFIG -------------------------------------------------------
  { name: "prefs-nodes", expect: ".prefs", steps: [openPrefs] },
  { name: "prefs-nodes-xfer", expect: ".prefs", query: "?xfer=1", steps: [openPrefs] },
  { name: "prefs-nodes-remove-armed", expect: '.prefs button:has-text("REMOVE MACHINE?")', steps: [openPrefs, { click: '.prefs .gone button[aria-label^="remove machine"]' }] },
  { name: "prefs-nodes-scanning", expect: ".prefs", steps: [openPrefs, { click: '.prefs button:has-text("RESCAN")', settle: 100 }] },
  { name: "prefs-nodes-hover-establish", expect: ".prefs", steps: [openPrefs, { hover: '.prefs button:has-text("ESTABLISH") >> nth=0' }] },
  { name: "prefs-nodes-offline", expect: ".prefs", query: "?servers=down", steps: [openPrefs] },
  { name: "prefs-nodes-first-run", expect: ".prefs", query: "?servers=0", steps: [openPrefs] },
  { name: "prefs-connections", expect: ".prefs", query: "?xfer=1", steps: prefsSection("CONNECTIONS") },
  { name: "prefs-connections-github", expect: ".prefs", query: "?xfer=1", steps: [...prefsSection("CONNECTIONS"), { click: '.prefs button:text-is("SIGN IN") >> nth=0' }] },
  { name: "prefs-connections-github-code", expect: ".gh-code", query: "?xfer=1", steps: [...prefsSection("CONNECTIONS"), { click: '.prefs button:text-is("SIGN IN") >> nth=0' }, { click: '.prefs button:has-text("SIGN IN TO GITHUB")', settle: 6000 }] },
  { name: "prefs-key-vault", expect: ".prefs", steps: prefsSection("KEY VAULT") },
  { name: "prefs-comms", expect: ".prefs", steps: prefsSection("COMMS") },
  { name: "prefs-identities", expect: ".prefs", storage: CHAT, steps: prefsSection("IDENTITIES") },
  { name: "prefs-alerts", expect: ".prefs", steps: prefsSection("ALERTS") },
  { name: "prefs-ice", expect: ".prefs", steps: prefsSection("ICE") },
  { name: "prefs-cyberware", expect: ".prefs", steps: prefsSection("CYBERWARE") },
  { name: "prefs-rig-control", expect: ".prefs", steps: prefsSection("RIG CONTROL") },
  { name: "prefs-rig-control-old", expect: ".prefs", query: "?rig=old", steps: prefsSection("RIG CONTROL") },
  { name: "prefs-updates", expect: ".prefs", steps: prefsSection("UPDATES") },
  { name: "prefs-updates-offers", expect: ".prefs", query: "?update=1", steps: prefsSection("UPDATES") },
  { name: "prefs-updates-postponed", expect: '.prefs .rig-st:has-text("POSTPONED")', query: "?update=postponed", steps: [...prefsSection("UPDATES"), { click: '.prefs button[aria-label^="UPDATE deck"]' }, { click: '.prefs button[aria-label^="UPDATE deck"]' }] },
  // DECK CONFIG › OPTICS (#22): theme, colour mode, lexicon. The stored mode Netrunner lacks shows its
  // fallback line; an id this Deck does not know shows the default family's; arrows pick in a group.
  { name: "prefs-appearance", expect: ".prefs .ui-choice", steps: prefsSection("OPTICS") },
  { name: "prefs-appearance-fallback", expect: ".prefs .ui-choice", storage: { "deck.appearance": '{"v":1,"theme":"netrunner","mode":"light","lexicon":"netrunner"}' }, steps: prefsSection("OPTICS") },
  { name: "prefs-appearance-unknown", expect: ".prefs .ui-choice", storage: { "deck.appearance": '{"v":1,"theme":"orbital","mode":"system","lexicon":"netrunner"}' }, steps: prefsSection("OPTICS") },
  { name: "prefs-appearance-keyboard", expect: '.prefs .ui-choice >> nth=2', steps: [...prefsSection("OPTICS"), { focus: ".prefs .ui-choice >> nth=2 >> [aria-checked=true]" }, { press: "ArrowRight" }] },
  { name: "dialog-add-node", expect: ".dlgbox.addhost", steps: [openPrefs, { click: '.prefs button:has-text("ADD NODE")' }] },
  { name: "dialog-add-node-checked", expect: ".addhost .hfound", steps: [openPrefs, { click: '.prefs button:has-text("ADD NODE")' }, { fill: ".addhost input >> nth=0", value: "dev" }, { fill: ".addhost input >> nth=1", value: "box.example.com" }, { click: '.addhost button:has-text("CHECK")', settle: 1500 }] },
  { name: "dialog-add-node-error", expect: ".addhost .herr", steps: [openPrefs, { click: '.prefs button:has-text("ADD NODE")' }, { fill: ".addhost input >> nth=0", value: "dev" }, { fill: ".addhost input >> nth=1", value: "down.example.com" }, { click: '.addhost button:has-text("CHECK")', settle: 1500 }] },

  // ---- update offers, focus-visible --------------------------------------
  { name: "update-offer-titlebar", query: "?update=1", storage: TERM, load: 4000 },
  { name: "hover-vtab", storage: TERM, steps: [{ hover: vtab("LOADOUT") }] },
  { name: "hover-gear", storage: TERM, steps: [{ hover: ".titlebar .gear" }] },
  { name: "focus-visible-titlebar", storage: TERM, steps: [{ tab: 1 }] },
  { name: "focus-visible-vtab-loadout", storage: TERM, steps: [{ tab: 2 }] },
  { name: "focus-visible-scope-menu", storage: TERM, steps: [{ tab: 1 }, { press: "ArrowDown" }, { press: "ArrowDown" }] },
  { name: "focus-visible-gear", storage: TERM, steps: [{ focus: ".titlebar .gear" }, { press: "Shift+Tab" }, { press: "Tab" }] },
  { name: "focus-visible-prefs", expect: ".prefs", steps: [openPrefs, { tab: 3 }] },
  { name: "focus-visible-dialog", storage: TERM, steps: [{ click: '.tabs .tab.add' }, { tab: 2 }] },
  { name: "focus-visible-sidebar", storage: TERM, steps: [{ focus: '.side .add.new >> nth=0' }, { press: "Shift+Tab" }, { press: "Tab" }] },
];
