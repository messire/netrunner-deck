/**
 * RUNS at the size of a working day (#257–#259), `?orchestra=runs` (src/standin-runs.ts): the tree, the marks of the runs, the way back to
 * a MAIN. No text of a lexicon in a selector: one file for every look and for the Deck before #245.
 */
export { FIXED_TIME } from "./scenarios-redesign.mjs";
const S = (name, storage = {}, steps = [], o = {}) => ({ name, query: "?orchestra=runs", storage: { "deck.sideWidth": "330", ...storage }, steps, ...o });
const on = (id) => `deck-server/try|${id}`;
const REPOS = { "deck.runs.view": "repositories" }, ORCH = { "deck.runs.view": "orchestrators" };
const open = (...ids) => ({ "deck.orchestra.open": JSON.stringify(Object.fromEntries(ids.map((id) => [`card:${on(id)}`, true]))) });
const FOLD = { "deck.srv.folded": JSON.stringify({ herdr: true }) };
const CLOSED = { "deck.tree.nodeMode": JSON.stringify({ [on("w4")]: "closed" }) };
const RECENT = Object.fromEntries(["w3:p2", "w4:p1", "w5:p3", "w6:p2"].map((id) => [on(id), Date.UTC(2026, 11, 27, 11, 55)]));
export const scenarios = [
  // A branch folded, a run chosen
  S("tree", { ...REPOS, ...FOLD, ...CLOSED, "deck.selectedPane": on("w3:p1") }),
  S("tree-hover", { ...REPOS, ...FOLD, ...CLOSED, "deck.selectedPane": on("w3:p1") }, [{ hover: ".rv-repos .ss .nm >> nth=4" }]),
  // The keyboard on a worktree, the pointer on a repository: the + of each head
  S("tree-heads", { ...REPOS, ...FOLD, ...CLOSED, "deck.selectedPane": on("w3:p1") }, [{ focus: ".rv-repos .wt-tab .rn >> nth=1" }, { press: "Shift+Tab" }, { press: "Tab" }, { hover: ".rv-repos .rp-hd .nm" }]),
  S("tree-create", { ...REPOS, ...FOLD, ...CLOSED, "deck.selectedPane": on("w3:p1") }, [{ hover: ".rv-repos .ss-new >> nth=0" }]),
  // The chosen run is inside the folded branch
  S("tree-inside", { ...REPOS, ...FOLD, ...CLOSED, "deck.selectedPane": on("w4:p1") }),
  // The MAIN with 60 runs, one of them chosen; the one with 16 in every state
  S("matrix-60", { ...ORCH, ...FOLD, ...open("w8:p1"), "deck.selectedPane": on("w8:p6") }),
  S("matrix-16", { ...ORCH, ...FOLD, ...open("w5:p1"), "deck.selectedPane": on("w5:p4") }),
  // The keyboard on one mark, the pointer on another, the chosen one beside them
  S("matrix-keys", { ...ORCH, ...FOLD, ...open("w8:p1"), "deck.selectedPane": on("w8:p6") }, [{ focus: ".cell >> nth=18" }, { press: "ArrowDown" }, { hover: ".cell >> nth=20" }]),
  S("main", { ...ORCH, ...FOLD, ...open("w2:p1", "w2:p2"), "deck.selectedPane": on("w2:p2") }),
  // The map of all tabs: some stopped a short while ago
  S("map", { ...REPOS, ...FOLD, "deck.tree.mode": "closed", "deck.selectedPane": on("w3:p2"), "deck.activity": JSON.stringify(RECENT) }),
  // ↩ MAIN in a worker's head (#258): one level down, two levels down, its MAIN after the press, a MAIN that is closed
  S("worker", { ...ORCH, ...FOLD, ...open("w2:p1", "w2:p2"), "deck.selectedPane": on("w3:p1") }),
  S("worker-hover", { ...ORCH, ...FOLD, ...open("w2:p1", "w2:p2"), "deck.selectedPane": on("w3:p2") }, [{ hover: ".to-main" }]),
  S("worker-back", { ...ORCH, ...FOLD, ...open("w2:p1", "w2:p2"), "deck.selectedPane": on("w3:p2") }, [{ click: ".to-main" }]),
  S("worker-gone", { ...ORCH, ...FOLD, "deck.selectedPane": on("w3:p1") }, [], { query: "?orchestra=runs&gone" }),
  S("main-hover", { ...ORCH, ...FOLD, "deck.selectedPane": on("w3:p1") }, [{ hover: ".oc-open >> nth=1" }]),
  S("standalone", { ...ORCH, ...FOLD, "deck.selectedPane": on("w2:p3") }),
];
