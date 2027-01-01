import { readdirSync, readFileSync } from "node:fs";
import type * as Web from "solid-js/web";
import { createServer, type ViteDevServer } from "vite";
import solid from "vite-plugin-solid";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { AgentStatus, Tree } from "../api";
import { follow } from "../nav";
import { indexTree } from "../tree";

// The tests run without a DOM, so the components are compiled to strings here.
type Name = "RegionHead" | "Row" | "Button" | "IconButton" | "Tag" | "Badge" | "Dialog" | "Notice" | "Switch" | "ServerSection" | "ActionCard" | "CardActions" | "Option" | "NodeSection" | "TaskProgress" | "MenuRow" | "InlineEdit";
let vite: ViteDevServer;
let web: typeof Web;
let ui: Record<Name, (p: never) => never>;
beforeAll(async () => {
  vite = await createServer({ configFile: false, mode: "production", logLevel: "error", appType: "custom", cacheDir: "node_modules/.vite-ui-test", optimizeDeps: { noDiscovery: true }, server: { middlewareMode: true, ws: false, watch: null }, ssr: { noExternal: ["solid-js"], resolve: { conditions: ["node"], externalConditions: ["node"] } }, plugins: [solid({ dev: false, ssr: true, solid: { generate: "ssr", hydratable: false } })] });
  web = await vite.ssrLoadModule("solid-js/web") as typeof Web;
  ui = await vite.ssrLoadModule("/src/ui/index.ts") as typeof ui;
}, 30_000);
afterAll(() => vite?.close());

const html = (c: Name, p: Record<string, unknown>) => web.renderToString(() => web.createComponent(ui[c], p as never)).replace(/<!--.*?-->/g, "");
/** The same with each drawing cut down to its key. */
const bare = (s: string) => s.replace(/<svg[^>]*data-icon="([\w.]+)".*?<\/svg>/g, "<svg $1>");
const open = (s: string) => s.slice(0, s.indexOf(">") + 1);

describe("Button", () => {
  it("is a native button that does not submit, and passes its attributes through", () => {
    const b = open(html("Button", { children: "REFRESH", title: "again", disabled: true, "aria-pressed": true }));
    expect(b).toMatch(/^<button/);
    expect(b).toContain('type="button"');
    expect(b).toContain('title="again"');
    expect(b).toContain('aria-pressed="true"');
    expect(b).toContain("disabled");
    expect(b).toContain("v-secondary");
  });
  it("keeps the type a form needs", () => expect(open(html("Button", { type: "submit", children: "OK" }))).toContain('type="submit"'));
  it("holds both labels while asking to confirm, so the width cannot change", () => {
    const rest = html("Button", { variant: "danger", confirm: "CONFIRM", children: "DELETE" });
    const armed = html("Button", { variant: "danger", confirm: "CONFIRM", armed: true, children: "DELETE" });
    for (const s of [rest, armed]) { expect(s).toContain("DELETE"); expect(s).toContain("CONFIRM"); }
    expect(rest).toMatch(/is-off[^>]*>CONFIRM/);
    expect(armed).toMatch(/is-off[^>]*>DELETE/);
    expect(open(armed)).toContain("is-armed");
  });
  it("names the key that does the same: a cap that is not read out, and aria-keyshortcuts (#238)", () => {
    const s = html("Button", { children: "CANCEL", keyName: "Esc" });
    expect(open(s)).toContain('aria-keyshortcuts="Escape"');
    expect(s).toContain('<kbd class="ui-kbd" aria-hidden="true">Esc</kbd>');
    expect(html("Button", { children: "A" })).not.toContain("kbd");
  });
  it("an icon button has a name, and its glyph is not read out", () => {
    const s = html("IconButton", { label: "Close", variant: "quiet", children: "✕" });
    expect(open(s)).toContain('aria-label="Close"');
    expect(s).toContain('aria-hidden="true"');
  });
});

describe("RegionHead and Row (#233)", () => {
  it("a head that folds: the title is the button that says so, and the actions stand outside it", () => {
    const head = (o: Record<string, unknown>) => html("RegionHead", { title: "RUNS", onFold: () => {}, actions: web.ssr('<button class="mine">ALL</button>'), ...o });
    expect(head({ open: true })).toMatch(/<button type="button" class="ui-region-t" aria-expanded="true"><span>RUNS<\/span><\/button>/);
    expect(head({ open: false })).toContain('aria-expanded="false"');
    expect(head({ open: false })).toMatch(/class="ui-icon ui-fold" data-icon="nav.fold"/);
    expect(head({ open: true })).toContain('class="ui-icon ui-fold is-open"');
    expect(head({ open: true })).toMatch(/<\/button>.*<span class="ui-region-a"[^>]*><button class="mine">/);
  });
  it("a press on the actions does not fold (the handler the text rendering leaves out)", () => {
    expect(readFileSync("src/ui/Region.tsx", "utf8")).toMatch(/class="ui-region-a" onClick=\{\(e\) => e\.stopPropagation\(\)\}/);
  });
  it("without a fold it is a plain title, and only a named seal is asked for", () => {
    const plain = html("RegionHead", { title: "RUNS" });
    expect(plain).not.toContain("<button");
    expect(plain).toContain('class="ui-region-rule"');
    expect(html("RegionHead", { title: "RUNS", seal: "map" })).toContain("seal-map");
  });
  it("a row says its tone as a class", () => {
    for (const tone of ["attention", "success", "error"]) expect(open(html("Row", { name: "a", tone }))).toContain(`is-${tone}`);
  });
  it("a button's label is an element of its own, so it can end in an ellipsis", () => expect(html("Button", { children: "RESTORE" })).toContain('<span class="ui-tx">RESTORE</span>'));
});

describe("the row under a report (RunActs, #59)", () => {
  const row = async (o: { state: "open" | "closed" | "offline"; pane_id?: string | null; error?: string }) => {
    const { RunActs } = await vite.ssrLoadModule("/src/components/RunReport.tsx") as { RunActs: (p: never) => never };
    const report = { run: "a", title: "CI", restorable: true, turn: 1, type: "completed", at: 0, pane_id: null, ...o };
    return web.renderToString(() => web.createComponent(RunActs, { report, error: o.error, on: {} } as never)).replace(/<!--.*?-->/g, "");
  };
  it("a closed run: CLOSED stays in view with RESTORE RUN alone; the server away: the reason is on screen", async () => {
    const { wording } = await vite.ssrLoadModule("/src/lexicon/copy.ts") as typeof import("../lexicon/copy");
    const closed = await row({ state: "closed" });
    expect(closed).toContain("run-acts stays");
    expect(closed).toContain(wording.comms.runClosed);
    expect(closed).toContain(wording.comms.restoreRun);
    expect(closed).not.toContain(`>${wording.comms.closeRun}<`);
    const away = await row({ state: "open", pane_id: "w1:p4", error: "link down" });
    expect(away).toContain("run-acts stays");
    expect(away).toMatch(/run-err[^>]*>link down</);
    expect(away).toContain(wording.comms.closeRun);
    const off = await row({ state: "offline", pane_id: "w1:p4" });
    expect(off.match(/<button[^>]*disabled/g)).toHaveLength(2);
  });
});

describe("Tag and Badge", () => {
  it("a tag without an action is plain text", () => {
    const s = html("Tag", { children: "#Docs", count: 0 });
    expect(s).toMatch(/^<span/);
    expect(s).not.toContain("<button");
    expect(s).not.toContain("aria-pressed");
    expect(s).toContain("#Docs");
    expect(s).toMatch(/ui-n[^>]*>0</);
  });
  it("a filter tag is a native button that says whether it is on", () => {
    const tag = (selected: boolean) => open(html("Tag", { children: "#docs", selected, onClick: () => {} }));
    expect(tag(true)).toMatch(/^<button.*aria-pressed="true"/);
    expect(tag(false)).toMatch(/^<button.*aria-pressed="false"/);
  });
  it("a badge is passive, and a domain colour wins over the tone", () => {
    expect(html("Badge", { children: "LOCAL", tone: "warning" })).toMatch(/^<span class="[^"]*tone-warning/);
    const s = open(html("Badge", { children: "NEW", tone: "warning", color: "var(--status-sync-there)" }));
    expect(s).toContain("is-state");
    expect(s).not.toContain("tone-");
    expect(s).toContain("--ui-state:var(--status-sync-there)");
  });
});

describe("Dialog", () => {
  const dlg = (p: Record<string, unknown>) => html("Dialog", { onClose: () => {}, ...p });
  it("is the veil with the box as its first child (what <Reveal as=\"window\"> animates)", () => {
    const s = dlg({ title: "NEW TAB", label: "x", children: "body" });
    expect(s).toMatch(/^<div class="veil"><div class="dlgbox t-neutral" role="dialog" aria-modal="true" aria-label="x"\s*><div class="dlgt"><div id="[^"]*">NEW TAB<\/div><\/div><div class="dlgb">body<\/div><\/div><\/div>$/);
  });
  it("size, layer and the box's layout class map to the existing classes", () => {
    expect(open(dlg({ size: "wide", class: "xfer" }))).toBe('<div class="veil">');
    expect(dlg({ size: "wide", class: "xfer" })).toContain('<div class="dlgbox t-neutral wiz xfer"');
    expect(open(dlg({ layer: "over-panel" }))).toBe('<div class="veil addhost-veil">');
  });
  it("is a named modal dialog: by its label, else by its heading (#238)", () => {
    const named = dlg({ label: "ADD NODE", title: "T" });
    expect(named).toMatch(/role="dialog" aria-modal="true" aria-label="ADD NODE"/);
    expect(named).not.toContain("aria-labelledby");
    const s = dlg({ title: "T" }), id = /aria-labelledby="([^"]+)"/.exec(s)![1];
    expect(s).toContain(`<div id="${id}">T</div>`);
  });
  it("a tone: its class, its sign, and a destroying one is an alert (#238)", () => {
    expect(bare(dlg({ title: "T", tone: "danger" }))).toMatch(/class="dlgbox t-danger" role="alertdialog".*<svg state\.warning>/);
    expect(bare(dlg({ title: "T", tone: "warning", icon: "state.input" }))).toMatch(/class="dlgbox t-warning" role="dialog".*<svg state\.input>/);
    expect(dlg({ title: "T" })).not.toContain("<svg");
  });
  it("a heading and its crumb: plain text or parts, the crumb after a space", () => {
    // Whether the space is its own text node is `joinedHeading` (dialogRules.test.ts); the markup is the same.
    expect(dlg({ title: "NEW WORKTREE", crumb: "› repo" })).toContain('>NEW WORKTREE <span class="crumb">› repo</span></div>');
    expect(dlg({ title: ["SYNC 3"], crumb: "› a" })).toContain('>SYNC 3 <span class="crumb">› a</span></div>');
    expect(dlg({ title: "RENAME" })).toContain('>RENAME</div></div>');
  });
  it("the footer: hint at the left and a spacer, then the actions; none without actions", () => {
    expect(dlg({ hint: "Esc", actions: "A" })).toContain('<div class="dlga"><span class="micro">Esc</span><span class="sp"></span>A</div>');
    expect(dlg({ hint: "", actions: "A" })).toContain('<span class="micro"></span><span class="sp"></span>A');
    expect(dlg({ actions: "A" })).toContain('<div class="dlga">A</div>');
    expect(dlg({ hint: "Esc" })).not.toContain("dlga");
  });
  it("a split footer keeps its spacer without a hint (the dialog draws it, not the actions)", () => {
    expect(dlg({ footer: "split", actions: "A" })).toContain('<div class="dlga"><span class="sp"></span>A</div>');
    expect(dlg({ footer: "split", hint: "Esc", actions: "A" })).toContain('<div class="dlga"><span class="micro">Esc</span><span class="sp"></span>A</div>');
  });
});

describe("Notice", () => {
  it("each tone: the same block, the sign of its state, the text in one box (#233, #234)", () => {
    for (const [tone, sign] of [["danger", "failed"], ["warning", "warning"], ["success", "done"]])
      expect(bare(html("Notice", { tone, children: "text" }))).toBe(`<div class="ui-notice t-${tone}"><svg state.${sign}><div>text</div></div>`);
  });
});

describe("Switch", () => {
  it("is a native switch button that says its state and its name", () => {
    const on = html("Switch", { checked: true, label: "alerts", onChange: () => {} });
    expect(on).toMatch(/^<button class="sw" role="switch" aria-checked="true" aria-label="alerts"/);
    expect(html("Switch", { checked: false, label: "x", onChange: () => {} })).toContain('aria-checked="false"');
    expect(html("Switch", { checked: false, label: "x", disabled: true, onChange: () => {} })).toContain("disabled");
    expect(html("Switch", { checked: false, label: "x", onChange: () => {} })).not.toContain("disabled");
  });
});

describe("ServerSection", () => {
  const sec = (p: Record<string, unknown>) => html("ServerSection", { name: "deck", link: "ok", down: false, folded: false, onFold: () => {}, title: "t", count: 3, children: "body", ...p });
  it("keeps the classes of both places it replaced", () => {
    expect(open(sec({ variant: "tree" }))).toBe('<div class="srv-sec ">');
    expect(open(sec({ variant: "view", down: true }))).toBe('<div class="srv-sec view-sec down">');
  });
  it("a down server's tree is locked; a view shows its error instead, so it has nothing to lock", () => {
    expect(sec({ variant: "tree", down: true })).toMatch(/class="srv-body"[^>]*inert/);
    expect(sec({ variant: "tree", down: false })).toContain('aria-disabled="false"');
    expect(sec({ variant: "view", down: true })).toContain('<div class="srv-body">body</div>');
  });
  it("the header: fold arrow that says its state, link mark, name, marks, count", () => {
    const s = sec({ variant: "view", folded: true, link: "wait", marks: "M" });
    expect(s).toContain('aria-expanded="false"');
    expect(bare(s)).toMatch(/<svg nav\.fold><\/button><svg state\.queued><span class="nm">DECK<\/span>M<span class="cnt">3<\/span>/);
  });
});

describe("ActionCard, CardActions", () => {
  it("each kind keeps the classes the chat and the dialogs style", () => {
    const card = (kind: string, width?: string) => open(html("ActionCard", { kind, width, heading: "▲ H", children: "" }));
    expect(card("menu")).toBe('<div class="chat-menu">');
    expect(card("question")).toBe('<div class="chat-menu ask">');
    expect(card("plan")).toBe('<div class="chat-menu ask plan">');
    expect(card("signin")).toBe('<div class="chat-menu ask signin">');
    expect(card("signin", "fill")).toBe('<div class="chat-menu ask signin gh">');
    expect(html("ActionCard", { kind: "plan", heading: "THE PLAN IS READY", children: "B" }).replace(/<svg.*?<\/svg>/, "▲")).toBe('<div class="chat-menu ask plan"><div class="cm-title">▲THE PLAN IS READY</div>B</div>');
  });
  it("the action row: buttons then a spacer, or a note at the left and the buttons at the right", () => {
    expect(html("CardActions", { children: "B" })).toBe('<div class="cm-foot">B<span class="sp"></span></div>');
    expect(html("CardActions", { note: "N", children: "B" })).toBe('<div class="cm-foot">NB<span class="sp"></span></div>');
    expect(html("CardActions", { align: "end", note: "N", children: "B" })).toBe('<div class="cm-foot">N<span class="sp"></span>B</div>');
  });
});

describe("Option", () => {
  it("mark, label and hint; the cursor or the selected value marked with `cur`", () => {
    expect(html("Option", { mark: 1, label: "CLAUDE", hint: "a run", state: "cursor", onPick: () => {} })).toBe('<button class="cm-opt cur"><span class="n">1</span><span class="lb">CLAUDE<span class="hint">a run</span></span></button>');
    expect(html("Option", { mark: "", label: "a", hint: "", disabled: true, onPick: () => {} })).toBe('<button class="cm-opt " disabled><span class="n"></span><span class="lb">a</span></button>');
  });
  it("the selected value also says so to assistive tech; the cursor does not", () => {
    expect(open(html("Option", { mark: "□", label: "a", state: "selected", onPick: () => {} }))).toBe('<button class="cm-opt cur" aria-current="true">');
    expect(html("Option", { mark: 1, label: "a", state: "cursor", onPick: () => {} })).not.toContain("aria-current");
    expect(html("Option", { mark: 1, label: "a", onPick: () => {} })).not.toContain("aria-current");
  });
});

describe("MenuRow", () => {
  const row = (p: Record<string, unknown>) => html("MenuRow", { onPick: () => {}, label: "CLOSE", ...p });
  it("a menu row keeps the menu's class form: danger, off, armed, cursor", () => {
    expect(row({ list: "menu" })).toBe('<div class="menu-item    "><span>CLOSE</span></div>');
    expect(open(row({ list: "menu", danger: true, state: "armed" }))).toBe('<div class="menu-item danger  armed ">');
    expect(open(row({ list: "menu", disabled: true, state: "cursor" }))).toBe('<div class="menu-item  off  cur">');
  });
  it("a filter row keeps the filter list's class form: danger, cursor", () => {
    expect(row({ list: "filter", hint: "Ctrl+K" })).toBe('<div class="menu-item  "><span>CLOSE</span><span class="hint">Ctrl+K</span></div>');
    expect(open(row({ list: "filter", danger: true, state: "cursor" }))).toBe('<div class="menu-item danger cur">');
  });
});

describe("InlineEdit", () => {
  it("is the screen's own field: its class and attributes pass through, the value is the name", () => {
    const s = html("InlineEdit", { class: "ren", value: "deck", "aria-label": "node name", blur: "cancel", onSave: () => {}, onCancel: () => {} });
    // (The server renderer pads a spread class with a space; the page sets it as given.)
    expect(s).toMatch(/^<input class="ren ?" aria-label="node name" value="deck"/);
  });
});

describe("NodeSection", () => {
  it("an open fold with the node's name; a service shows its last error under the body", () => {
    expect(bare(html("NodeSection", { kind: "settings", name: "deck", children: "B" }))).toBe('<details class="acc-server" open><summary><svg nav.fold><span class="lbl">DECK</span></summary>B</details>');
    expect(bare(html("NodeSection", { kind: "service", name: "deck", error: "down", children: "B" }))).toBe('<details class="acc-server ice-node" open><summary><svg nav.fold><span class="lbl">DECK</span></summary>B<div role="alert"><div class="ui-notice t-danger"><svg state.failed><div>down</div></div></div></details>');
  });
});

describe("TaskProgress", () => {
  it("a compact scale and the phase; says its figure, and none when the job does not", () => {
    expect(html("TaskProgress", { percent: 40, label: "Receiving" })).toBe('<div class="task-progress" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow="40"><span class="ui-scale  is-compact" aria-hidden="true"></span><span class="micro">Receiving</span></div>');
    const none = html("TaskProgress", { percent: null, label: "Receiving" });
    expect(none).not.toContain("aria-valuenow");
    expect(none).toContain('class="ui-scale is-none is-compact"');
  });
});

describe("StateIcon: a bookmark and the matrix say the same of a run (#103)", () => {
  type Parts = { Bookmarks: (p: never) => never; Orchestrators: (p: never) => never };
  let part: Parts;
  beforeAll(async () => {
    // The MAIN's card is open: its matrix is drawn. Read once, when the module loads.
    vi.stubGlobal("localStorage", { getItem: (k: string) => (k === "deck.orchestra.open" ? '{"card:m":true}' : null), setItem: () => {} });
    part = {
      Bookmarks: (await vite.ssrLoadModule("/src/components/Bookmarks.tsx")).default,
      Orchestrators: (await vite.ssrLoadModule("/src/components/Orchestrators.tsx")).default,
    };
  }, 30_000);
  afterAll(() => vi.unstubAllGlobals());

  /** A MAIN `m`, its worker `w` in this state, and a pane `sh` without an agent. */
  const tree = (status: AgentStatus, failed: boolean): Tree => ({
    workspaces: [{ workspace_id: "w1", label: "atlas" }],
    tabs: ["m", "w", "sh"].map((id) => ({ tab_id: `t-${id}`, workspace_id: "w1", label: id.toUpperCase() })),
    panes: ["m", "w", "sh"].map((id) => ({ pane_id: id, workspace_id: "w1", tab_id: `t-${id}`, agent: id === "sh" ? null : "claude", agent_status: id === "sh" ? "unknown" : status })),
    agents: ["m", "w"].map((id) => ({ pane_id: id, agent: "claude", agent_status: id === "m" ? "idle" : status })),
    roles: [{ pane_id: "m", main: true }, { pane_id: "w", main: false, started_by: "m", failed }],
  }) as unknown as Tree;
  /** The tip is not drawn here: what it says is the control's name too. */
  const tip = { handlers: () => ({}), describes: () => undefined };
  const draw = (c: keyof Parts, p: Record<string, unknown>) => web.renderToString(() => web.createComponent(part[c], { tip, ...p } as never)).replace(/<!--.*?-->/g, "");
  const attr = (tag: string, name: string) => tag.match(new RegExp(` ${name}="([^"]*)"`))?.[1];
  /** The first state drawn in this piece of the page. */
  const markOf = (s: string) => s.match(/data-icon="(?:state|run)\.(\w+)"/)?.[1];
  const list = [{ pane: "w", session: null }, { pane: "sh", session: null }];
  const bookmark = (t: Tree, name: string) => {
    const s = draw("Bookmarks", { tree: t, list, selectedPane: "w", serverName: () => "NODE-1" });
    const at = s.indexOf(`<button class="bm-it`, name === "W" ? 0 : s.indexOf(`>W<`));
    const button = s.slice(at, s.indexOf("</button>", at));
    return { mark: markOf(button), label: attr(open(button), "aria-label") };
  };
  const cell = (t: Tree) => {
    const s = draw("Orchestrators", { sections: [{ id: "", name: "", tree: t }], multi: false, mode: "all", selectedPane: null, srvFolded: {} });
    const tag = s.match(/<button role="gridcell"[^>]*>.*?<\/button>/)![0];
    return { mark: markOf(tag), label: attr(tag, "aria-label") };
  };

  const table: [AgentStatus, boolean, string, string][] = [
    ["working", false, "running", "EXECUTING"], ["working", true, "running", "EXECUTING"],
    ["blocked", false, "input", "INPUT REQUIRED"], ["blocked", true, "input", "INPUT REQUIRED"],
    ["idle", false, "idle", "STANDBY"], ["idle", true, "failed", "FAILED"],
    ["done", false, "idle", "STANDBY"], ["done", true, "failed", "FAILED"],
    ["unknown", false, "unknown", "UNKNOWN"], ["unknown", true, "failed", "FAILED"],
  ];
  it.each(table)("%s, failed %s: mark %s, %s", (status, failed, mark, word) => {
    const t = tree(status, failed);
    expect(cell(t)).toEqual({ mark, label: `W · ${word} · M › W · atlas · claude` });
    expect(bookmark(t, "W")).toEqual({ mark, label: `W · ${word} · M · NODE-1` });
  });
  it.each(table)("the rows of a MAIN and of a standalone run have it too: %s, failed %s: mark %s, %s (#111)", (status, failed, mark, word) => {
    const t = tree(status, failed);
    t.agents = t.agents!.map((a) => ({ ...a, agent_status: status }));
    t.roles = [{ pane_id: "m", main: true, failed }, { pane_id: "w", main: false, failed }] as never;
    const s = draw("Orchestrators", { sections: [{ id: "", name: "", tree: t }], multi: false, mode: "all", selectedPane: null, srvFolded: {} });
    const rows = [...s.matchAll(/<span class="ss-st" title="[^>]*>.*?<\/span>/g)];
    expect(rows.map((r) => [markOf(r[0]), attr(r[0], "title")])).toEqual([[mark, word], [mark, word]]);
  });
  it("a pane without an agent is no chat: its own status", () => {
    expect(bookmark(tree("idle", false), "SH")).toEqual({ mark: "unknown", label: "SH · UNKNOWN · NODE-1" });
  });
  it("of a server that cannot be reached is told from a live one by its mark and a word (#113)", () => {
    const t = tree("working", false);
    const s = draw("Bookmarks", { tree: t, list: [list[0]], selectedPane: null, serverName: () => "NODE-1", isOffline: () => true });
    expect(markOf(s)).toBe("unknown");
    expect(s).toContain(">OFFLINE<");
    expect(s).not.toContain("EXECUTING");
    expect(attr(s.match(/<button class="bm-it[^>]*>/)![0], "aria-label")).toBe("W · OFFLINE · M · NODE-1");
    expect(draw("Bookmarks", { tree: t, list: [list[0]], selectedPane: null, serverName: () => "NODE-1", isOffline: () => false })).not.toContain("OFFLINE");
  });
  it("of a closed session stays in the list, says so and can be removed (#113)", () => {
    const s = draw("Bookmarks", { tree: tree("idle", false), list: [{ pane: "gone", session: "s1", name: "report", closed: Date.UTC(2026, 0, 1, 12) }, { pane: "waits", session: null }], selectedPane: null, serverName: () => undefined });
    expect(s.match(/class="bm-line ui-row/g)).toHaveLength(1);
    expect(s).toContain(">report<");
    expect(s).toContain(">CLOSED<");
    expect(s).toMatch(/title="report · CLOSED · kept until [^"]*2026[^"]*, back when the run is restored"/);
    expect(s).toContain('aria-label="REMOVE BOOKMARK: report"');
    expect(s).not.toMatch(/<button class="bm-it/);
  });
  it("a new status shows on the same bookmark, not set again", () => {
    const next = tree("idle", true);
    const named = [{ pane: "w", session: null, name: "W" }, { pane: "sh", session: null, name: "SH" }];
    expect(follow(named, indexTree(next))).toBe(named);
    expect([bookmark(tree("working", false), "W").mark, bookmark(next, "W").mark]).toEqual(["running", "failed"]);
  });
});

describe("the diff between two versions of a bot (#73)", () => {
  const draw = async (d: unknown) => {
    const BotDiff = (await vite.ssrLoadModule("/src/components/BotDiff.tsx")).default as (p: never) => never;
    return web.renderToString(() => web.createComponent(BotDiff, { d } as never)).replace(/<!--.*?-->/g, "");
  };
  it("shows the fields of bot.json and the lines of each file, what goes and what comes", async () => {
    const s = await draw({
      from: 1, version: 3,
      files: [{ path: "check.py", change: "changed", lines: ["@@ -1,2 +1,2 @@", " import json", "-LIMIT = 10", "+LIMIT = 50"] }, { path: "lib.py", change: "added", lines: ["@@ -0,0 +1,1 @@", "+x = 1 < 2"] }],
      spec: [{ field: "limits.timeout_s", from: 30, to: 60 }, { field: "goal", from: null, to: "less noise" }],
    });
    expect(s).toContain("VERSION 1 → 3");
    expect([...s.matchAll(/<div class="(\w+)\s*">([^<]*)</g)].map((m) => [m[1], m[2]])).toEqual([
      ["del", "-limits.timeout_s: 30"], ["add", "+limits.timeout_s: 60"], ["add", "+goal: less noise"],
      ["f", "@@ -1,2 +1,2 @@"], ["same", " import json"], ["del", "-LIMIT = 10"], ["add", "+LIMIT = 50"],
      ["f", "@@ -0,0 +1,1 @@"], ["add", "+x = 1 &lt; 2"],
    ]);
    expect(s).toContain("check.py · changed");
    expect(s).toContain("lib.py · added");
  });
  it("says so when nothing differs", async () => expect(await draw({ from: 1, version: 2, files: [], spec: [] })).toContain("no differences"));
});

// ---- Source scans -------------------------------------------------------------------
// They read the source as text, so each one is proved on a planted sample first: a scan
// that cannot fire is no check.

/** The text from the bracket at `at` to its partner (strings and templates are skipped over). */
function balanced(src: string, at: number): string {
  const open = src[at], close = open === "{" ? "}" : open === "(" ? ")" : "]";
  let depth = 0;
  for (let i = at; i < src.length; i++) {
    const c = src[i];
    if (c === '"' || c === "'") { const j = src.indexOf(c, i + 1); if (j < 0) break; i = j; continue; }
    if (c === open) depth++;
    else if (c === close && --depth === 0) return src.slice(at, i + 1);
  }
  return src.slice(at);
}

/**
 * Every class expression of a source, whatever its form: `class="…"`, `class={…}`,
 * `className`, `classList={{…}}`, and in code `el.className = …`, `el.classList.add(…)`.
 */
function classExprs(src: string): string[] {
  const out: string[] = [];
  for (const m of src.matchAll(/\b(?:class|className|classList)\s*=\s*|\.classList\.(?:add|toggle|replace)\(/g)) {
    const i = m.index + m[0].length;
    if (m[0].endsWith("(")) { out.push(balanced(src, i - 1)); continue; }
    const c = src[i];
    if (c === '"' || c === "'" || c === "`") out.push(src.slice(i, src.indexOf(c, i + 1) + 1));
    else if (c === "{") out.push(balanced(src, i));
    else out.push(src.slice(i, src.indexOf(";", i) < 0 ? undefined : src.indexOf(";", i)));
  }
  return out;
}

/** The class names an expression can produce: the words of its string literals (a template's `${…}` parts left out). */
function classTokens(expr: string): Set<string> {
  const words = new Set<string>();
  for (const [lit] of expr.matchAll(/"(?:[^"\\\n]|\\.)*"|'(?:[^'\\\n]|\\.)*'|`(?:[^`\\]|\\.)*`/g)) {
    for (const w of lit.slice(1, -1).replace(/\$\{[^}]*\}/g, " ").split(/\s+/)) if (w) words.add(w);
  }
  return words;
}

/** Class expressions of a source that use any of `names`, unless `allowed` accepts the expression. */
const classUses = (src: string, names: string[], allowed: (tokens: Set<string>) => boolean = () => false) =>
  classExprs(src).filter((e) => { const t = classTokens(e); return names.some((n) => t.has(n)) && !allowed(t); });

/** Window, document or element listeners for keys and presses, however they are added. */
const pressListeners = (src: string) =>
  [...src.matchAll(/\baddEventListener\(\s*["'`](keydown|keyup|mousedown|pointerdown)["'`]|\.on(keydown|keyup|mousedown|pointerdown)\s*=(?!=)/g)].map((m) => m[0]);

/**
 * A hand-made armed confirm or a hand-made "focus after the tick": a timer whose callback
 * focuses or selects, a timer that disarms, a blur handler that disarms by hand.
 */
const handTimers = (src: string) => [
  ...[...src.matchAll(/\b(?:window\.)?(?:setTimeout|requestAnimationFrame)\(/g)].map((m) => balanced(src, m.index + m[0].length - 1)).filter((call) => /\.(focus|select)\(|\b(disarm|setArmed)\b/.test(call)),
  ...[...src.matchAll(/\bonBlur=\{/g)].map((m) => balanced(src, m.index + m[0].length - 1)).filter((h) => /\bdisarm\b/.test(h)),
];

describe("the source scans fire on planted samples", () => {
  it("class expressions in every form", () => {
    const sample = [
      '<div class="repo-error x">', "<div class={ok() ? 'a' : \"xfer-warn\"}>", '<div classList={{ "xfer-done": done() }} />',
      "<div class={`a ${b()} repo-error`} />", 'el.classList.add("xfer-warn")', 'el.className = "repo-error";',
    ];
    for (const s of sample) expect(classUses(s, ["repo-error", "xfer-warn", "xfer-done"]), s).toHaveLength(1);
    expect(classUses('<div class="repo-errors">repo-error</div>', ["repo-error"])).toEqual([]);
    expect(classUses('<div class={`seg ${x}`}><i /></div>', ["seg"])).toHaveLength(1);
    expect(classUses('<div class="veil zoom">', ["veil"], (t) => t.has("zoom"))).toEqual([]);
    expect(classUses('<div class={x ? "veil" : "veil other"}>', ["veil"], (t) => t.has("zoom"))).toHaveLength(1);
  });
  it("key and press listeners", () => {
    for (const s of ['window.addEventListener("keydown", f, true)', "document.addEventListener('mousedown', f)", "el.addEventListener(`pointerdown`, f)", "window.onkeydown = f"]) expect(pressListeners(s), s).toHaveLength(1);
    expect(pressListeners('window.addEventListener("resize", f); if (window.onkeydown == null) {}')).toEqual([]);
  });
  it("hand-made timers that focus or disarm, and blur handlers that disarm", () => {
    for (const s of [
      "ref={(el) => setTimeout(() => el.focus(), 0)}", "setTimeout(() => { el.focus(); el.select(); })", "window.setTimeout(() => input?.focus(), 0)",
      "requestAnimationFrame(() => box.querySelector('x')?.focus())", "setTimeout(() => setArmed(null), 3000)", "onBlur={() => arming.disarm()}",
    ]) expect(handTimers(s), s).toHaveLength(1);
    expect(handTimers("setTimeout(() => setHeld(false), 2500); onBlur={() => save()}")).toEqual([]);
  });
});

describe("one implementation", () => {
  const src = new URL("../", import.meta.url);
  const screens = readdirSync(new URL("styles/", src)).map((f) => readFileSync(new URL(`styles/${f}`, src), "utf8")).join("\n").replace(/\/\*[\s\S]*?\*\//g, "");
  const all = readdirSync(src, { recursive: true, encoding: "utf8" }).map((f) => f.replace(/\\/g, "/")).filter((f) => /\.tsx?$/.test(f) && !/\.test\.tsx?$/.test(f));
  const tsx = all.filter((f) => f.endsWith(".tsx"));
  const read = (f: string) => readFileSync(new URL(f, src), "utf8");
  /** Screens: everything outside the shared controls. */
  const outsideUi = (fs: string[]) => fs.filter((f) => !f.startsWith("ui/"));
  const using = (fs: string[], names: string[], allowed?: (t: Set<string>) => boolean) => fs.filter((f) => classUses(read(f), names, allowed).length);

  it("the scans see the tree (the file list is not empty, the samples above are found in it)", () => {
    expect(tsx.length).toBeGreaterThan(30);
    expect(using(["ui/Notice.tsx"], ["ui-notice"])).toEqual(["ui/Notice.tsx"]);
    expect(using(["ui/Dialog.tsx"], ["dlgbox"])).toEqual(["ui/Dialog.tsx"]);
    expect(pressListeners(read("ui/dialogRules.ts"))).toHaveLength(1);
  });
  it("screens only place the shared controls", () => {
    const look = /(^|;)\s*(color|background[\w-]*|border[\w-]*|clip-path|box-shadow|text-shadow|filter|font[\w-]*|letter-spacing|--ui-[\w-]*)\s*:/;
    const bad = [...screens.matchAll(/([^{}]+)\{([^{}]*)\}/g)].filter(([, sel, body]) => sel.split(",").some((s) => /\.ui-[^\s>+~]*$/.test(s.trim())) && look.test(body)).map(([rule]) => rule.trim());
    expect(bad).toEqual([]);
  });
  it("the replaced families are gone from the styles and the screens", () => {
    expect(screens).not.toMatch(/\.(abtn|hs-pill|btn|chip|clone-progress|xfer-progress)(?![\w-])/);
    expect(using(tsx, ["abtn", "hs-pill", "btn", "chip", "clone-progress", "xfer-progress"])).toEqual([]);
  });
  it("every modal dialog is the one Dialog: no screen builds its own veil, box, heading or footer", () => {
    // The chat's image zoom is a lightbox, not a dialog: it shares the backdrop only.
    expect(using(tsx.filter((f) => f !== "ui/Dialog.tsx"), ["veil", "addhost-veil", "dlgbox", "dlgt", "dlga", "wiz"], (t) => t.has("zoom"))).toEqual([]);
  });
  it("Markdown and HTML that the Deck did not write are drawn by the one md() (src/markdown.ts)", () => {
    expect(all.filter((f) => /DOMPurify|from "marked"/.test(read(f)))).toEqual(["markdown.ts"]);
  });
  it("dialog and card notices are the one Notice", () => {
    expect(using(tsx.filter((f) => f !== "ui/Notice.tsx"), ["repo-error", "xfer-warn", "xfer-done"])).toEqual([]);
  });
  it("every on/off switch is the one Switch (the static mark of a gone machine is not a control)", () => {
    expect(using(tsx.filter((f) => f !== "ui/Switch.tsx"), ["sw"], (t) => t.has("off"))).toEqual([]);
    expect(tsx.filter((f) => f !== "ui/Switch.tsx").filter((f) => /role=["{'`]*switch/.test(read(f)))).toEqual([]);
  });
  it("server sections are the one ServerSection (the run tree and the views)", () => {
    expect(using(tsx.filter((f) => f !== "ui/ServerSection.tsx"), ["srv-sec", "srv-body"])).toEqual([]);
  });
  it("cards that wait for the user are the one ActionCard with CardActions", () => {
    expect(using(tsx.filter((f) => f !== "ui/Card.tsx"), ["chat-menu", "cm-title", "cm-foot"])).toEqual([]);
  });
  it("pick-list options are the one Option", () => {
    expect(using(tsx.filter((f) => f !== "ui/Option.tsx"), ["cm-opt"])).toEqual([]);
  });
  it("popup list rows are the one MenuRow (a list's static \"nothing here\" line is not a row)", () => {
    expect(using(tsx.filter((f) => f !== "ui/MenuRow.tsx"), ["menu-item"], (t) => t.has("off") && t.size === 2)).toEqual([]);
  });
  it("node sections in Deck Config are the one NodeSection", () => {
    expect(using(tsx.filter((f) => f !== "ui/NodeSection.tsx"), ["acc-server"])).toEqual([]);
  });
  it("job progress is the one TaskProgress, (QuotaBar stays the quota gauge)", () => {
    expect(using(tsx.filter((f) => f !== "ui/TaskProgress.tsx"), ["seg", "task-progress"])).toEqual([]);
  });
  it("two-step confirms and late focus go through createArmed / focusSoon: no hand-made timer focuses or disarms", () => {
    expect(outsideUi(all).filter((f) => handTimers(read(f)).length).map((f) => `${f}: ${handTimers(read(f))[0]}`)).toEqual([]);
  });
  it("key and press listeners are the shared ones (Dialog, listenWindowKeys, listenOutsidePress), except the app's own", () => {
    // App: the global shortcuts. ChatView: the image zoom (a lightbox, not a dialog).
    // TerminalView: a left press inside xterm stays there (selection), it does not close anything.
    const allowed: Record<string, number> = { "App.tsx": 1, "components/ChatView.tsx": 1, "components/TerminalView.tsx": 1 };
    const found = Object.fromEntries(outsideUi(all).map((f) => [f, pressListeners(read(f)).length]).filter(([, n]) => n));
    expect(found).toEqual(allowed);
  });
  it("the chat's log is not measured by the grid it stands in: a long chat was laid out twice at every key (#158)", () => {
    expect(screens).toMatch(/\.chat-log\{contain:size;/);
  });
  it("the text prompt exists once (no local PromptBox copies)", () => {
    const copies = tsx.filter((f) => f !== "components/PromptBox.tsx").filter((f) => /(const|function)\s+PromptBox\b/.test(read(f)));
    expect(copies).toEqual([]);
  });
});
