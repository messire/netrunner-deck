/**
 * The notices over the page and the dialogs that warn (#238). `__deckNotice` (development builds, App.tsx)
 * raises one as the app does. No text of a lexicon in a selector.
 */
export const FIXED_TIME = Date.UTC(2026, 11, 27, 12, 0, 0);
const CHAT = { "deck.selectedPane": "deck-server/try|w1:p2" };
const TERM = { "deck.selectedPane": "herdr|w1:p1" };
const dock = (open) => ({ ...CHAT, "deck.dock": JSON.stringify({ open, pinned: { [open]: true } }) });
const raise = (...list) => ({ eval: list.map((e) => `__deckNotice({...${JSON.stringify(e)},action:${e.act ? `{label:${JSON.stringify(e.act)},run(){}}` : "undefined"}})`).join(";") });
const RU = "удалённый репозиторий отказал: ветка «исправление-синхронизации» разошлась с origin, и объединить их без решения человека нельзя";
const LONG = `${RU}\nhint: Diverging branches can't be fast-forwarded, you need to either:\nhint:   git merge --no-ff\nhint: or:\nhint:   git rebase\nhint: Disable this message with "git config advice.diverging false"`;
const E = {
  failed: { tone: "danger", source: "worktree.create", text: "a branch named 'feature/search' already exists" },
  long: { tone: "danger", source: "pull", text: `${RU}…`, detail: LONG },
  ask: { tone: "warning", sign: "input", source: "Исправить синхронизацию очередей между узлами сборки @ build-server-staging", text: "ждёт ответа: удалить старый индекс и построить его заново?", act: "OPEN", key: "a" },
  lost: { tone: "danger", sign: "lost", source: "build-box", text: "no contact: ssh: connect timed out", act: "DECK CONFIG" },
  done: { tone: "success", source: "tests @ herdr", text: "finished its turn", act: "OPEN", key: "b" },
  info: { tone: "info", source: "atlas", text: "pulling main…" },
};
const S = (name, query = "", storage = CHAT, steps = [], o = {}) => ({ name, query, storage, steps, ...o });
export const scenarios = [
  S("notice-three", "", CHAT, [raise(E.failed, E.failed, E.failed, E.done, E.ask)], { expect: ".ui-note" }),
  S("notice-lost", "", TERM, [raise(E.info, E.lost, E.done)], { expect: ".ui-note" }),
  S("notice-long", "", CHAT, [raise(E.long, E.ask, E.failed), { click: ".ui-note .ui-fold" }], { expect: ".ui-note-d" }),
  S("notice-dock", "", dock("quickhacks"), [raise(E.long, E.ask, E.done)], { expect: ".ui-note" }),
  S("notice-view", "", {}, [{ click: ".titlebar .vtab:nth-of-type(3)" }, raise(E.failed, E.long), { focus: ".ui-note-x" }], { expect: ".ui-note" }),
  S("notice-over-dialog", "", TERM, [{ click: ".tabs .tab.add" }, raise(E.failed)], { expect: ".dlgbox" }),
  S("alert-delete", "?constructs=life", dock("constructs"), [{ rightClick: '[data-bot="vps|bot-atlas"]' }, { click: ".menu .menu-item >> nth=-1", settle: 800 }], { expect: ".dlgbox.t-danger" }),
];
