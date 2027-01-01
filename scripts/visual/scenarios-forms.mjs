/**
 * ARCHIVES, UPLINK, the settings, the palette, the menus and the forms (#243): their states, one scenario each.
 * As in `scenarios-redesign.mjs`, no text of a lexicon in a selector.
 */
export const FIXED_TIME = Date.UTC(2026, 11, 27, 12, 0, 0);
const TERM = { "deck.selectedPane": "herdr|w1:p1" };
const CHAT = { "deck.selectedPane": "deck-server/try|w1:p2" };
const ARCHIVE = { "deck.archive.open": JSON.stringify(Object.fromEntries(["atlas|c:/workspace/atlas", "atlas|c:/workspace/atlas.worktrees/feature/import-retries", "atlas-console|c:/workspace/atlas-console", "billing-service|c:/workspace/acme/platform/services/finance/billing-service", "billing-service|c:/workspace/acme/platform/services/finance/billing-service.worktrees/feature/invoices-in-two-currencies-with-rounding-per-line", "alpha|d:/projects/alpha"].map((k) => [`herdr:${k}`, true]))) };
const trial = ".side .srv-sec >> nth=1";
const view = (n) => ({ click: `.titlebar .vtab:nth-of-type(${n})` });
const config = (n) => [{ press: "Control+," }, { click: `.prefs .pnav a >> nth=${n}` }];
const body = ".prefs .pbody:not([hidden])";
const addNode = [...config(0), { click: ".prefs .ui-btn.v-primary >> nth=-1" }];
const node = (user, host) => [...addNode, { fill: ".addhost input >> nth=0", value: user }, { fill: ".addhost input >> nth=1", value: host }, { press: "Enter", settle: 1500 }];
/** The menu of a row, its entry `n` with a submenu (0 COPY TO, 1 MOVE TO), the first target. */
const transfer = (row, n) => [{ rightClick: row }, { hover: `.menu .menu-item:has(.ui-fold) >> nth=${n}` }, { click: ".menu.sub .menu-item >> nth=0" }];
const S = (name, query = "", storage = {}, steps = [], o = {}) => ({ name, query, storage, steps, ...o });
export const scenarios = [
  // Groups, neighbours with a `root` each, runs unfolded at three places (src/standin-archive.ts).
  S("archives-tree", "?archive=tree", ARCHIVE, [view(4)]),
  S("archives-tree-full", "?archive=tree", ARCHIVE, [view(4), { click: ".ss.as .ac-when >> nth=1" }, { click: ".ss.as .ui-btn.v-danger >> nth=3" }], { expect: ".ss.as.is-full" }),
  S("archives-open", "", {}, [view(4), { click: ".awt >> nth=0" }, { click: ".awt >> nth=1" }]),
  S("archives-full", "", {}, [view(4), { click: ".awt >> nth=0" }, { click: ".ac-more >> nth=0" }], { expect: ".ss.as.is-full" }),
  S("archives-focus", "", {}, [view(4), { click: ".awt >> nth=0" }, { focus: ".ss.as .ui-btn >> nth=0" }, { press: "Shift+Tab" }]),
  S("archives-armed", "", {}, [view(4), { click: ".awt >> nth=0" }, { click: ".ss.as .ui-btn.v-danger >> nth=0" }], { expect: ".ui-btn.is-armed" }),
  S("archives-empty", "", {}, [view(4), { fill: ".archive .arc-q", value: "nothing-matches-this" }]),
  S("archives-offline", "?xfer=1", {}, [view(4)]),
  S("uplink-folded", "?uplink=many", {}, [view(3), { click: ".upd-hd >> nth=0" }, { click: ".upd-hd >> nth=2" }, { focus: ".upd-tg >> nth=3" }], { expect: ".upd-hd" }),
  S("uplink-empty", "", {}, [view(3), { fill: ".archive .arc-q", value: "nothing-matches-this" }]),
  S("uplink-offline", "?servers=down", {}, [view(3)]),
  ...["nodes", "connections", "vault", "comms", "identities", "look", "alerts", "ice", "cyberware", "rig", "updates"].map((n, i) => S(`config-${n}`, n === "ice" || n === "cyberware" ? "?ice&persona=1" : n === "identities" ? "?orch=1" : "?update=1", CHAT, config(i))),
  S("config-nodes-offline", "?servers=down", {}, config(0)),
  S("config-nodes-gone", "?xfer=1", {}, config(0)),
  S("config-connections-remote", "?xfer=1", {}, config(1)),
  S("config-vault-invalid", "", {}, [...config(2), { fill: `${body} .sec-key >> nth=0`, value: "1 bad key" }]),
  S("palette-empty", "", TERM, [{ press: "Control+k" }, { type: "zzzzqqq" }]),
  S("palette-keys", "", TERM, [{ press: "Control+k" }, { press: "ArrowDown" }, { press: "ArrowDown" }]),
  S("palette-identities", "", CHAT, [{ press: "F1" }], { expect: ".palette" }),
  S("menu-keys", "", TERM, [{ rightClick: ".side .wt-hd >> nth=0" }, { press: "ArrowDown" }, { press: "ArrowDown" }]),
  S("menu-sub", "?xfer=1", TERM, [{ rightClick: `${trial} >> .wt-hd >> nth=0` }, { hover: ".menu .menu-item:has(.ui-fold) >> nth=0" }], { expect: ".menu.sub" }),
  S("dialog-tab", "", TERM, [{ click: ".tabs .tab.add" }], { expect: ".dlgbox" }),
  S("dialog-worktree", "?xfer=1", TERM, [{ click: `${trial} >> .rp-hd .add` }], { expect: ".dlgbox" }),
  S("dialog-clone", "", TERM, [{ click: ":is(.side .tr-btn.repo, .side .row.srv .add) >> nth=0" }, { type: "https://github.com/o/a-repository-with-a-long-name-for-the-field.git" }], { expect: ".dlgbox" }),
  S("dialog-path", "", TERM, [{ click: ":is(.side .tr-btn.repo, .side .row.srv .add) >> nth=0" }, { type: "C:\\Workspace\\очень-длинный-путь\\к-папке-проекта\\with-a-very-long-name\\and-one-more-level" }], { expect: ".dlgbox" }),
  S("dialog-transfer", "?xfer=1", TERM, transfer(`${trial} >> .rp-hd >> nth=0`, 0), { expect: ".dlgbox.xfer" }),
  S("dialog-transfer-some", "?xfer=1", TERM, [...transfer(`${trial} >> .rp-hd >> nth=0`, 1), { click: ".xfer [role=radio] >> nth=1" }], { expect: ".dlgbox.xfer" }),
  S("dialog-transfer-loadout", "?xfer=1", {}, [view(2), ...transfer(".hf >> nth=2", 0)], { expect: ".dlgbox.xfer" }),
  S("dialog-node-invalid", "", {}, node("dev", "-bad host")),
  S("dialog-node-error", "", {}, node("dev", "down-box")),
  S("dialog-node-found", "", {}, node("dev", "build-box")),
  S("dialog-identity", "", CHAT, [{ scrollIntoView: ".side .tr-btn.repo.cy" }, { click: ".side .tr-btn.repo.cy" }], { expect: ".signin-box" }),
  S("dialog-identity-code", "", CHAT, [{ scrollIntoView: ".side .tr-btn.repo.cy" }, { click: ".side .tr-btn.repo.cy" }, { click: ".signin-box .v-primary", settle: 1500 }], { expect: ".signin-link" }),
];
