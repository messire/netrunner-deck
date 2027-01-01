import { For, Show, batch, createEffect, createMemo, createSignal, on, onCleanup, onMount } from "solid-js";
import { Rows } from "../rows";
import Reveal from "./Reveal";
import { serverOf } from "../servers";
import { syncAt, type SyncTable } from "../gitSync";
import { accountLabel, usageOf, type AgentStatus, type Account, type AccountList, type Pane, type Tab, type Tree, type Workspace } from "../api";
import { accountName, ordered, renamingAccount, setAccountName, setRenamingAccount } from "../accountPrefs";
import {
  FOLDED_KEY, buildForest, contains, ctxPct, firstPane, isActive, loadFolded, loadMode, loadNodeModes, loadOpen, nextMode, saveMode, saveNodeModes, saveOpen, toggleFolded, waiting,
  type RepoNode, type RootNode, type SessionNode, type SpaceNode, type TabNode, type TreeMode,
} from "../tree";
import { lexicon, runState } from "../lexicon";
import { wording } from "../lexicon/copy";
import { Badge, FoldIcon, Icon, InlineEdit, QuotaBar, QuotaEnso, RegionHead, RUN_STATE, RunMark, ServerSection } from "../ui";
import { effectOn, tokenValue, treePlates } from "../theme/engine";
import type { StateName } from "../theme/icons";
import Orchestrators, { AddButton, ServerMark, type MainRetry, type NodeNote, type OrchestraSection } from "./Orchestrators";
import Bookmarks from "./Bookmarks";
import { CellGrid, Legend, createRunTip, runTipView, spoken, type About, type RunTip } from "./Cells";
import type { Bookmark } from "../nav";
import { loadView, orchestraServers, saveView, stateOf, type RunsView } from "../orchestra";

export type { NodeNote };
export interface SwitchError { number: number; message: string }

/** A server's part of the tree; the tree is split into these when more than one server is shown. */
export interface SidebarSection {
  id: string;
  name: string;
  /** Online, or why not (the section turns red, its tree dims). */
  error?: string | null;
  connecting?: boolean;
  /** Its data is not the newest, or it does not tell everything. */
  mark?: NodeNote | null;
  tree?: Tree;
}

interface Props {
  tree?: Tree;
  accounts?: AccountList;
  /** Emails in the order of AUTO-SWITCH → ORDER on that server: the cards stand and are numbered in it. */
  accountsOrder?: string[];
  /** Why the server's account list failed; shown in the Accounts block, the rest of the UI stays alive. */
  accountsError?: string | null;
  /** Name of the server (machine) whose accounts these are. */
  accountsServer?: string;
  /** "+": sign in to another account on that machine. */
  onAddAccount?: () => void;
  /** An account whose stored sign-in no longer works: sign in to it again. */
  onReloginAccount?: (email: string) => void;
  /** Account number of the switch in flight, null/undefined when idle. */
  switching?: number | null;
  switchError?: SwitchError | null;
  selectedPane: string | null;
  /** Bookmarked sessions, and taking one off. */
  bookmarks?: Bookmark[];
  /** Whether a server cannot be reached now: its bookmarks say so. */
  isOffline?: (server: string) => boolean;
  onUnmark?: (paneId: string) => void;
  onSelectPane: (paneId: string) => void;
  onSwitchAccount: (number: number) => void;
  onRefreshAccounts: () => void;
  /** Last message/output time per pane (ms); orders the session map, newest first. */
  activity?: Map<string, number>;
  /** Clock for the map's active/idle colouring (ticks once a minute). */
  now?: number;
  /** Git behind/ahead per server and checkout (UPLINK). */
  gitSync?: SyncTable;
  /** Right-click menus; App owns the actions. */
  onWorkspaceMenu: (e: MouseEvent, w: Workspace) => void;
  onTabMenu: (e: MouseEvent, t: Tab) => void;
  onPaneMenu: (e: MouseEvent, pane: Pane) => void;
  onAccountMenu: (e: MouseEvent, a: Account) => void;
  /** Right-click on a repository row (COPY TO / MOVE TO). */
  onRepoMenu?: (e: MouseEvent, r: RepoNode) => void;
  /** Create at any level, like Herdr: space (optionally cloned from one), tab, split. */
  /** + OPEN REPOSITORY (or "+" on a server section): open a repository as a new space. */
  onNewRepo: (server?: string) => void;
  /** More than one server shown: one section each. Empty or one = the plain tree. */
  sections?: SidebarSection[];
  /** No server connected at all: the first-run / empty state instead of the tree. */
  empty?: () => unknown;
  /** "+" on a repository row: a new linked worktree inside it (`root` = its main checkout). */
  onNewWorktree: (repoLabel: string, root: string, server?: string) => void;
  /** "+" on a space (worktree) row: a new tab/session in it. */
  onNewTab: (workspaceId: string) => void;
  onSplit: (paneId: string) => void;
  /** ORCHESTRATORS (#51): + NEW MAIN / + NEW RUN on a server (a folder is picked first). */
  onNewMain?: (server: string) => void;
  onNewRun?: (server: string) => void;
  mainRetry?: MainRetry | null;
  onRetryMain?: () => void;
}

type Node = RootNode | TabNode;

/** The two views of RUNS, left to right. */
const VIEWS: RunsView[] = ["orchestrators", "repositories"];

const storage = () => (typeof localStorage === "undefined" ? undefined : localStorage);

/**
 * Sidebar (M6): one tree — repo › space › tab › session — instead of the old
 * Spaces list plus a status-sorted Agents list. Herdr's server order is kept at
 * every level; urgency is a pinned WAITING strip above the tree, not a sort.
 */
export default function Sidebar(p: Props) {
  // Folded sections (a click on the plate toggles; remembered per section).
  const folded = (key: string) => { try { return localStorage.getItem(`deck.${key}Folded`) === "1"; } catch { return false; } };
  const remember = (key: string, v: boolean) => { try { localStorage.setItem(`deck.${key}Folded`, v ? "1" : "0"); } catch { /* storage unavailable */ } };
  const [accountsFolded, setAccountsFoldedRaw] = createSignal(folded("accounts"));
  const setAccountsFolded = (v: boolean) => { setAccountsFoldedRaw(v); remember("accounts", v); };
  const [mapFolded, setMapFoldedRaw] = createSignal(folded("map"));
  const setMapFolded = (v: boolean) => { setMapFoldedRaw(v); remember("map", v); };
  // REPOSITORIES shows every chat at its own place; who started whom is ORCHESTRATORS' (#50).
  const forest = createMemo(() => buildForest(p.tree, { nest: false }));
  const roots = () => forest().roots;
  const gitOf = (s: SpaceNode) => {
    const path = s.workspace.worktree?.checkout_path;
    return path ? syncAt(p.gitSync, serverOf(s.workspace.workspace_id), path) : undefined;
  };
  const waits = createMemo(() => waiting(roots()).map((w) => ({ id: w.session.id, ...w })));
  // RUNS › ORCHESTRATORS / REPOSITORIES (#50): the pick is kept even while no
  // server that knows orchestrators is linked (the tabs are then hidden).
  const orchestras = createMemo(() => orchestraServers(p.tree));
  const [runsView, setRunsView] = createSignal<RunsView>(loadView(storage()));
  const shownView = (): RunsView => (orchestras().length ? runsView() : "repositories");
  let aside: HTMLElement | undefined;
  const scrollOf: Partial<Record<RunsView, number>> = {};
  const pickView = (v: RunsView) => {
    if (v === runsView()) return;
    if (aside) scrollOf[shownView()] = aside.scrollTop;
    setRunsView(v);
    saveView(storage(), v);
    const back = scrollOf[v];
    // Again once a folding block (the INPUT REQUIRED strip) has grown back.
    if (aside && back !== undefined) for (const ms of [0, 450]) setTimeout(() => { if (aside && runsView() === v) aside.scrollTop = back; }, ms);
  };
  /** The two tabs show their short names while a full one does not fit: how wide it is depends on the theme's font and the lexicon. */
  const [tight, setTight] = createSignal(false);
  const fitTabs = (row: HTMLDivElement) => onMount(() => {
    const words = [...row.querySelectorAll<HTMLElement>(".rv-tab .long")];
    const look = () => setTight(words.some((w) => {
      // Fractions count: a word a third of a pixel too wide already ends in an ellipsis.
      const tab = w.parentElement!, s = getComputedStyle(tab);
      const room = tab.getBoundingClientRect().width - [s.paddingLeft, s.paddingRight, s.borderLeftWidth].reduce((n, x) => n + parseFloat(x), 0);
      return w.getBoundingClientRect().width > room;
    }));
    const sizes = new ResizeObserver(look);
    for (const el of [row, ...words]) sizes.observe(el);
    onCleanup(() => sizes.disconnect());
  });
  const tabKey = (e: KeyboardEvent) => {
    if (e.key !== "ArrowLeft" && e.key !== "ArrowRight" && e.key !== "Home" && e.key !== "End") return;
    e.preventDefault();
    const i = VIEWS.indexOf(runsView());
    const next = e.key === "Home" ? VIEWS[0] : e.key === "End" ? VIEWS[VIEWS.length - 1] : VIEWS[(i + (e.key === "ArrowRight" ? 1 : VIEWS.length - 1)) % VIEWS.length];
    pickView(next);
    queueMicrotask(() => document.getElementById(`rv-tab-${next}`)?.focus());
  };
  /** The servers ORCHESTRATORS shows: those that know orchestrators (the others stay in REPOSITORIES). */
  const orchestraSections = createMemo((): OrchestraSection[] => {
    const known = orchestras();
    if ((p.sections?.length ?? 0) > 1) return (p.sections ?? []).filter((s) => known.includes(s.id));
    return known.length ? [{ id: known[0], name: known[0], tree: p.tree }] : [];
  });
  // Totals for the folded SESSIONS plate: repos · worktrees (spaces) · sessions (panes with an agent).
  const totals = createMemo(() => {
    const t = p.tree;
    const repos = roots().filter((r) => r.kind === "repo").length;
    const spaces = t?.workspaces.length ?? 0;
    const sessions = t?.panes.filter((x) => x.agent).length ?? 0;
    return { repos, spaces, sessions };
  });

  // Split tabs folded (or unfolded again) by hand; everything else is open.
  const [open, setOpen] = createSignal<Record<string, boolean>>(loadOpen(storage()));
  const isOpen = (n: Node) => open()[n.id] ?? true;
  const toggle = (n: Node, e: MouseEvent) => {
    e.stopPropagation();
    const next = { ...open(), [n.id]: !isOpen(n) };
    setOpen(next);
    saveOpen(storage(), next);
  };
  // Server sections folded by the user (remembered per server).
  const [srvFolded, setSrvFolded] = createSignal<Record<string, boolean>>(loadFolded(storage()));
  const foldServer = (id: string, e: MouseEvent) => { e.stopPropagation(); setSrvFolded(toggleFolded(storage(), srvFolded(), id)); };
  // Repository and worktree headers: closed → active only → everything, remembered per node.
  const [nodeModes, setNodeModes] = createSignal<Record<string, TreeMode>>(loadNodeModes(storage()));
  // SESSIONS: closed → active only → everything; each step starts with nothing folded by hand.
  const [mode, setMode] = createSignal<TreeMode>(loadMode(storage()));
  const cycleMode = () => batch(() => {
    setMode(nextMode(mode()));
    saveMode(storage(), mode());
    setOpen({});
    saveOpen(storage(), {});
    setSrvFolded({});
    storage()?.removeItem(FOLDED_KEY);
    setNodeModes({});
    saveNodeModes(storage(), {});
  });
  const modeLabel = (m: TreeMode) => ({ closed: "", active: lexicon.states.active, all: "ALL" })[m];
  // The mode badge flashes once when SESSIONS changes mode (a new badge is drawn when it appears).
  let modeBadge: HTMLElement | undefined;
  let badgePulse: Animation | undefined;
  createEffect(on(mode, () => queueMicrotask(() => { if (modeBadge?.isConnected) badgePulse = pulseBadge(modeBadge); }), { defer: true }));
  createEffect(() => { if (!effectOn("pulse")) { badgePulse?.cancel(); badgePulse = undefined; } });
  const modeHint = (m: TreeMode) => wording.sidebar.modeHint[m];
  /** Repository / worktree toggle: the section arrow (▶ closed, turned ▼ for everything), a diamond for active only. */
  const ModeIcon = (q: { m: TreeMode }) => (
    <Show when={!plates()} fallback={<i class="tp-arr" classList={{ on: q.m !== "closed", part: q.m === "active" }} />}>
      <Show when={q.m === "active"} fallback={<FoldIcon open={q.m === "all"} />}><Icon name="nav.filter" /></Show>
    </Show>
  );
  /** REPOSITORIES as framed plates, where the family draws them (#259, src/styles/tree-plates.css): the same rows with more to see on each. */
  const plates = () => !!treePlates();
  const kindTag = (k: string | null) => (!k ? "SH" : /claude/i.test(k) ? "CC" : k.slice(0, 2).toUpperCase());
  /** The line under a list that makes one more; the + on its head stays for a folded one. */
  const NewRepo = (q: { hint: string; onClick: () => void }) => (
    <button type="button" class="tr-btn repo" title={q.hint} onClick={() => q.onClick()}><span class="ln" /><span class="acc" /><span class="tab">+ Open repository</span><span class="ln" /></button>
  );
  const seen = (n: Node | SessionNode) => mode() !== "active" || isActive(n);
  /** A node's own mode; without one it follows its parent (a repository) or SESSIONS. */
  const baseMode = (): TreeMode => (mode() === "active" ? "active" : "all");
  const repoMode = (r: RepoNode): TreeMode => nodeModes()[r.id] ?? baseMode();
  const spaceMode = (s: SpaceNode, parent?: RepoNode): TreeMode => {
    const inherited = parent ? repoMode(parent) : baseMode();
    return nodeModes()[s.id] ?? (inherited === "active" ? "active" : baseMode());
  };
  const setNodeMode = (id: string, m: TreeMode) => {
    const next = { ...nodeModes(), [id]: m };
    setNodeModes(next);
    saveNodeModes(storage(), next);
  };
  const cycleNode = (id: string, current: TreeMode, e: MouseEvent) => { e.stopPropagation(); setNodeMode(id, nextMode(current)); };
  const shows = (m: TreeMode, n: Node | SessionNode) => m === "all" || (m === "active" && isActive(n));
  /** A click on a worktree's header shows its session; when that is on screen already, it cycles the header's toggle. */
  const selectSpace = (s: SpaceNode, m: TreeMode, e: MouseEvent) => {
    const pane = firstPane(s);
    if (!pane || contains(s, p.selectedPane)) { cycleNode(s.id, m, e); return; }
    if (m === "closed") setNodeMode(s.id, "all");
    p.onSelectPane(pane.pane_id);
  };
  /** A click on a split tab shows its session; when that is on screen already, it folds the tab. */
  const select = (n: Node, e: MouseEvent) => {
    const pane = firstPane(n);
    if (!pane || contains(n, p.selectedPane)) { toggle(n, e); return; }
    if (!isOpen(n)) toggle(n, e);
    p.onSelectPane(pane.pane_id);
  };
  const stop = (e: MouseEvent, fn: () => void) => { e.stopPropagation(); fn(); };
  const newWorktree = (r: RepoNode) => {
    const ws = (r.spaces.find((s) => s.root) ?? r.spaces[0])?.workspace;
    const root = ws?.worktree?.checkout_path;
    if (root) p.onNewWorktree(r.label, root, serverOf(ws.workspace_id) || undefined);
  };
  const tip = createRunTip();
  /** Panes whose last turn failed, as their server says (`Tree.roles`). */
  const failed = createMemo(() => failedPanes(p.tree));
  const markOf = (status: AgentStatus, ids: string[]) => RUN_STATE[stateOf(status, ids.some((id) => failed().has(id)))];
  const wordOf = (status: AgentStatus, mark: StateName) => (mark === "failed" ? lexicon.states.failed : runState(status));

  /** A session's sign, and what is said of it in its tip and to a screen reader. */
  const markOfSession = (s: SessionNode): StateName => (!s.agent && !s.pane.agent ? "shell" : markOf(s.status, [s.id]));
  const aboutSession = (s: SessionNode, name: string, path?: string): About => {
    const state = markOfSession(s), ctx = ctxPct(s.agent?.tokens ?? s.pane.tokens);
    return { name, state, word: state === "shell" ? "SHELL" : wordOf(s.status, state), lines: [path, s.main && wording.sidebar.mainHint, [s.agentKind, ctx !== null && `context ${ctx}%`].filter(Boolean).join(" · "), s.pane.cwd] };
  };

  const SessionRow = (q: { s: SessionNode; level: "tab" | "pane"; tab: Tab }) => {
    const mark = () => markOfSession(q.s);
    const shell = () => mark() === "shell";
    const name = () => (q.level === "tab" ? q.tab.label : q.s.label);
    const about = () => aboutSession(q.s, name());
    const word = () => about().word;
    return (
      <div class="ss-line">
        <div class={`ss ui-row is-run ${q.s.id === p.selectedPane ? "sel" : ""}`}
             onClick={() => p.onSelectPane(q.s.id)}
             onContextMenu={(e) => { e.preventDefault(); q.level === "tab" ? p.onTabMenu(e, q.tab) : p.onPaneMenu(e, q.s.pane); }}>
          <button type="button" class={`nm rn ${shell() ? "sh" : ""}`} aria-label={spoken(about())} aria-current={q.s.id === p.selectedPane ? "true" : undefined} {...tip.handlers(about)}>{name()}</button>
          <button class="add" title="split (pane.split)" onClick={(e) => stop(e, () => p.onSplit(q.s.id))}><Icon name="action.add" /></button>
          <Show when={plates()}><span class="kd" aria-hidden="true">{kindTag(q.s.agentKind)}</span></Show>
        </div>
        <span class="ss-st" title={word()}><RunMark state={mark()} pulse={q.s.status === "blocked"} /></span>
      </div>
    );
  };

  const TabRow = (q: { t: TabNode; m: TreeMode }) => {
    const mark = () => markOf(q.t.status, q.t.sessions.map((s) => s.id));
    const word = () => wordOf(q.t.status, mark());
    const about = (): About => ({ name: q.t.tab.label, state: mark(), word: word(), lines: [q.t.sessions.map((s) => s.label).join(" · "), firstPane(q.t)?.cwd] });
    return (
    <Show when={!q.t.single} fallback={<SessionRow s={q.t.single!} level="tab" tab={q.t.tab} />}>
      <div class="ss-line">
        <div class={`ss ui-row is-run split ${!isOpen(q.t) && q.t.sessions.some((s) => s.id === p.selectedPane) ? "sel" : ""}`}
             onClick={(e) => select(q.t, e)} onContextMenu={(e) => { e.preventDefault(); p.onTabMenu(e, q.t.tab); }}>
          <button type="button" class="nm rn" aria-label={spoken(about())} {...tip.handlers(about)}>{q.t.tab.label}</button>
          <button class="add" title="split (pane.split)" onClick={(e) => stop(e, () => { const pane = firstPane(q.t); if (pane) p.onSplit(pane.pane_id); })}><Icon name="action.add" /></button>
          <span class="kd">{q.t.sessions.length}</span>
          <button class="tg" title={isOpen(q.t) ? "collapse" : "expand"} onClick={(e) => toggle(q.t, e)}><FoldIcon open={isOpen(q.t)} /></button>
        </div>
        <span class="ss-st" title={word()}><RunMark state={mark()} pulse={q.t.status === "blocked"} /></span>
      </div>
      <Reveal when={isOpen(q.t)}>
        <div class="ss-kids"><Rows each={q.t.sessions}>{(s) => <Reveal when={shows(q.m, s())}><SessionRow s={s()} level="pane" tab={q.t.tab} /></Reveal>}</Rows></div>
      </Reveal>
    </Show>
    );
  };

  const SpaceRow = (q: { s: SpaceNode; repo?: RepoNode }) => {
    const m = () => spaceMode(q.s, q.repo);
    const about = (): About => {
      const w = q.s.workspace.worktree, g = gitOf(q.s);
      return { name: w?.branch ?? q.s.workspace.label, lines: [q.s.root ? "primary checkout" : q.s.linked && "linked worktree",
        g?.behind ? `${g.behind} commit(s) behind ${g.upstream ?? "upstream"} · right-click → PULL` : "", g?.ahead ? `${g.ahead} commit(s) ahead of ${g.upstream ?? "upstream"}` : "", w?.checkout_path] };
    };
    return (
      <div class="wt-grp">
        <div class={`wt-hd ui-row ${m() === "closed" && contains(q.s, p.selectedPane) ? "sel" : ""}`}
             onClick={(e) => selectSpace(q.s, m(), e)} onContextMenu={(e) => { e.preventDefault(); p.onWorkspaceMenu(e, q.s.workspace); }}>
          <span class="wt-tab">
            <span class="wt-mk" classList={{ on: isActive(q.s) }}><Show when={!plates()}><Icon name={q.s.linked ? "nav.branch" : "nav.folder"} /></Show></span>
            <button type="button" class="nm rn" aria-label={spoken(about())} {...tip.handlers(about)}>{about().name}</button>
            <Show when={plates() && (q.s.root ? "ROOT" : q.s.linked && "⎇")}>{(is) => <Badge size="compact">{is()}</Badge>}</Show>
          </span>
          <Show when={gitOf(q.s)}>{(g) => (
            <>
              <Show when={g().behind}><span class="git behind"><Icon name="action.down" />{g().behind}</span></Show>
              <Show when={g().ahead}><span class="git ahead"><Icon name="action.up" />{g().ahead}</span></Show>
            </>
          )}</Show>
          <span class="wt-sp" />
          <span class="wt-cnt">{two(q.s.tabs.length)}</span>
          <AddButton label={wording.sidebar.newRun} hint={wording.sidebar.newRunHint} onClick={() => p.onNewTab(q.s.id)} />
          <button class="tg" title={modeHint(m())} onClick={(e) => cycleNode(q.s.id, m(), e)}><ModeIcon m={m()} /></button>
        </div>
        <Reveal when={m() !== "closed"}>
          <div class="wt-body">
            <Rows each={q.s.tabs}>{(t) => <Reveal when={shows(m(), t())}><TabRow t={t()} m={m()} /></Reveal>}</Rows>
            <Reveal when={m() === "active" && !isActive(q.s)}><div class="micro wt-none">{wording.sidebar.none}</div></Reveal>
            <Show when={plates()}><button type="button" class="tr-btn ss-new" title={wording.sidebar.newRunHint} onClick={() => p.onNewTab(q.s.id)}><span class="nl">{wording.sidebar.newRun}</span></button></Show>
          </div>
        </Reveal>
      </div>
    );
  };

  const RepoRow = (q: { r: RepoNode }) => {
    const m = () => repoMode(q.r);
    return (
      <div class="rp">
        <div class={`rp-hd ui-row ${m() === "closed" && contains(q.r, p.selectedPane) ? "sel" : ""}`} title={modeHint(m())}
             onClick={(e) => cycleNode(q.r.id, m(), e)} onContextMenu={(e) => { e.preventDefault(); p.onRepoMenu?.(e, q.r); }}>
          <Show when={plates()}><i class="rp-ac tl" /><i class="rp-ac br" /><i class="rp-dash t" /><i class="rp-dash b" /></Show>
          <span class="nm">{q.r.label}</span>
          <span class="cnt">{q.r.spaces.length}·{q.r.agents}</span>
          <AddButton label="New worktree" hint="new worktree in this repo (worktree.create)" onClick={() => newWorktree(q.r)} />
          <button class="tg" title={modeHint(m())} onClick={(e) => cycleNode(q.r.id, m(), e)}><ModeIcon m={m()} /></button>
        </div>
        <Reveal when={m() !== "closed"}>
          <div class="rp-body">
            <Rows each={q.r.spaces}>{(s) => <Reveal when={shows(m(), s())}><SpaceRow s={s()} repo={q.r} /></Reveal>}</Rows>
            <Show when={plates()}><button type="button" class="tr-btn wt" title="new worktree in this repo (worktree.create)" onClick={() => newWorktree(q.r)}><span class="tab">+ New worktree</span><span class="ln" /></button></Show>
          </div>
        </Reveal>
      </div>
    );
  };

  const Roots = (q: { roots: RootNode[] }) => (
    <Rows each={q.roots}>{(r) => <Reveal when={seen(r())}>{r().kind === "repo" ? <RepoRow r={r() as RepoNode} /> : <SpaceRow s={r() as SpaceNode} />}</Reveal>}</Rows>
  );

  return (
    <aside class="side" ref={(el) => (aside = el)}>
      <Bookmarks tip={tip} tree={p.tree} list={p.bookmarks ?? []} selectedPane={p.selectedPane} serverName={(id) => p.sections?.find((s) => s.id === id)?.name} isOffline={p.isOffline}
        onSelect={p.onSelectPane} onRemove={(id) => p.onUnmark?.(id)} onMenu={p.onPaneMenu} />
      <section class={`ui-region ${mode() !== "closed" ? "" : "is-folded"}`}>
        <RegionHead title={lexicon.sections.runs} seal="runs" open={mode() !== "closed"} meta={mode() !== "closed" ? <>{two(totals().sessions)} <span class="md" ref={(el) => (modeBadge = el)}>{modeLabel(mode())}</span></> : undefined} hint={modeHint(mode())} onFold={cycleMode} />
        <Reveal when={mode() === "closed"} as="menu">
          <div class="fold-stats" onClick={cycleMode}>
            <span class="y"><b>{totals().repos}</b> repo</span><span class="g"><b>{totals().spaces}</b> worktree</span><span class="d"><b>{totals().sessions}</b> {wording.sidebar.runWord}</span>
            <Show when={waits().length}><span class="o"><b>{waits().length}</b> {wording.sidebar.waitingWord}</span></Show>
          </div>
        </Reveal>
      <Reveal when={mode() !== "closed"}>

      <Show when={orchestras().length > 0}>
        <div class="rv-tabs ui-seg" classList={{ tight: tight() }} ref={fitTabs} role="tablist" aria-label={wording.sidebar.views.label}>
          <For each={VIEWS}>{(v) => (
            <button id={`rv-tab-${v}`} role="tab" class={`rv-tab ${v === runsView() ? "on" : ""}`} aria-selected={v === runsView()} aria-controls={`rv-panel-${v}`}
                    tabIndex={v === runsView() ? 0 : -1} aria-label={wording.sidebar.views[v]} title={`${wording.sidebar.views[v]} · ${wording.sidebar.views[`${v}Hint`]}`}
                    onClick={() => pickView(v)} onKeyDown={tabKey}>
              <span class="long">{wording.sidebar.views[v]}</span><span class="short" aria-hidden="true">{wording.sidebar.views[`${v}Short`]}</span>
            </button>
          )}</For>
        </div>
      </Show>

      {/* ORCHESTRATORS lists what waits in each MAIN card instead. */}
      <Reveal when={waits().length > 0 && shownView() === "repositories"}>
        <div class="pin" classList={{ "is-plates": plates() && shownView() === "repositories" }} style={treePlates()}>
          <div class="pl"><span>{wording.sidebar.waiting(waits().length)}</span><span>F2</span></div>
          <Rows each={waits()}>
            {(w) => {
              /** Where the session's own name begins. */
              const at = () => { const i = w().path.lastIndexOf(" / "); return i < 0 ? 0 : i + 3; };
              const about = () => aboutSession(w().session, w().path.slice(at()), at() ? w().path : undefined);
              return (
                <div class={`row ui-row is-attention ${w().id === p.selectedPane ? "sel" : ""}`} onClick={() => p.onSelectPane(w().id)}
                     onContextMenu={(e) => { e.preventDefault(); p.onPaneMenu(e, w().session.pane); }}>
                  <RunMark state="input" />
                  <button type="button" class="nm rn" aria-label={spoken(about())} {...tip.handlers(about)}><span class="path">{w().path.slice(0, at())}</span>{w().path.slice(at())}</button>
                  <Show when={plates() && shownView() === "repositories"}><span class="kd" aria-hidden="true">{kindTag(w().session.agentKind)}</span></Show>
                </div>
              );
            }}
          </Rows>
        </div>
      </Reveal>

      <Show when={!p.empty} fallback={p.empty?.() as never}>
      <Show when={p.tree} fallback={<div class="row micro">{wording.sidebar.connecting}</div>}>
        {/* Both views stay mounted: a switch keeps searches, filters and folds. */}
        <Show when={orchestras().length > 0}>
          <div id="rv-panel-orchestrators" role="tabpanel" aria-labelledby="rv-tab-orchestrators" class="tree oc-view" hidden={shownView() !== "orchestrators"}>
            <Orchestrators tip={tip} sections={orchestraSections()} multi={(p.sections?.length ?? 0) > 1} mode={mode() === "active" ? "active" : "all"}
              selectedPane={p.selectedPane} onSelectPane={p.onSelectPane} onPaneMenu={p.onPaneMenu}
              onNewMain={(id) => p.onNewMain?.(id)} onNewRun={(id) => (p.onNewRun ? p.onNewRun(id) : p.onNewRepo(id))}
              mainRetry={p.mainRetry} onRetryMain={p.onRetryMain} srvFolded={srvFolded()} onFoldServer={foldServer} />
          </div>
        </Show>
        <div id="rv-panel-repositories" role={orchestras().length ? "tabpanel" : undefined} aria-labelledby={orchestras().length ? "rv-tab-repositories" : undefined}
             class="rv-repos" classList={{ "is-plates": plates() }} style={treePlates()} hidden={shownView() !== "repositories"}>
        <Reveal when={mode() === "active" && !roots().some(isActive)}><div class="row micro">{wording.sidebar.none}</div></Reveal>
        <Show when={(p.sections?.length ?? 0) > 1} fallback={
          <div class="tree"><Roots roots={roots()} />
            <Show when={plates()} fallback={<button class="tr-btn repo ui-row is-bare" title="open a repository (new space)" onClick={() => p.onNewRepo()}>+ Open repository</button>}><NewRepo hint="open a repository (new space)" onClick={() => p.onNewRepo()} /></Show>
          </div>}>
          <div class="tree">
            <For each={p.sections?.map((s) => s.id)}>{(id) => {
              const sec = createMemo<SidebarSection>((prev) => p.sections?.find((s) => s.id === id) ?? prev, { id, name: id });
              const secForest = createMemo(() => buildForest(sec().tree, { nest: false }));
              const secRoots = () => secForest().roots;
              const panes = () => sec().tree?.panes.length ?? 0;
              return (
                <ServerSection variant="tree" name={sec().name} link={sec().error ? "bad" : sec().connecting ? "wait" : "ok"} down={!!sec().error}
                  folded={!!srvFolded()[id]} onFold={(e) => foldServer(id, e)} title={`${sec().error ?? sec().name} · click to ${srvFolded()[id] ? "unfold" : "fold"}`}
                  marks={<>
                    <ServerMark error={sec().error} mark={sec().mark} />
                    <Show when={!sec().error}><AddButton label="Open repository" hint={`open a repository on ${sec().name}`} onClick={() => p.onNewRepo(id)} /></Show>
                  </>} count={panes()}>
                  <Roots roots={secRoots()} />
                  <Show when={!secRoots().length && !sec().error}><div class="row micro">no spaces · + opens a repository</div></Show>
                  <Show when={plates() && !sec().error}><NewRepo hint={`open a repository on ${sec().name}`} onClick={() => p.onNewRepo(id)} /></Show>
                </ServerSection>
              );
            }}</For>
          </div>
        </Show>
        <Show when={plates()}><div class="tree-lg" aria-hidden="true"><span class="y">REPO</span><span class="g">WORKTREE</span><span class="d">{lexicon.entities.run.one}</span><span class="sh">SHELL</span></div></Show>
        </div>
      </Show>
      </Show>
      </Reveal>
      </section>

      <section class={`ui-region ${accountsFolded() ? "is-folded" : ""}`}>
      <RegionHead title={lexicon.sections.identities} seal="identities" open={!accountsFolded()} meta={p.accounts?.accounts.length ? two(p.accounts.accounts.length) : undefined} hint={wording.sidebar.identitiesHint(p.accountsServer)} onFold={() => setAccountsFolded(!accountsFolded())} />
      <div class="acc-where">
        <span title={p.accountsServer ? wording.sidebar.identitiesWhere : undefined}>{p.accountsServer ? `ON ${p.accountsServer.toUpperCase()}` : ""}</span>
        <Show when={!accountsFolded() && p.onAddAccount && p.accounts?.managed !== false && p.accounts?.accounts.length}>
          <button class="tr-btn repo cy" title={wording.sidebar.addIdentityHint} onClick={() => p.onAddAccount?.()}>{wording.sidebar.addIdentity}</button>
        </Show>
      </div>
      <Reveal when={accountsFolded() && p.accounts?.managed !== false && p.accounts?.accounts.length ? p.accounts : undefined}>
        {(acc) => {
          const active = () => acc().accounts.find((a) => a.active);
          const u = () => (active() ? usageOf(active()!) : null);
          return (
            <div class="bio is-folded" onClick={() => setAccountsFolded(false)} title={active()?.email ?? ""}>
              <div class="tm-name"><span class="acc">{active() ? accountLabel(active()!) : "—"}</span></div>
              <div class="tm-q">
                <QuotaBar none={lexicon.phrases.noData} compact id={`${active()?.email ?? ""}:5H:fold`} label="5H" pct={u()?.five ?? null} />
                <QuotaBar none={lexicon.phrases.noData} compact id={`${active()?.email ?? ""}:7D:fold`} label="7D" pct={u()?.week ?? null} />
              </div>
            </div>
          );
        }}
      </Reveal>
      <Reveal when={!accountsFolded()}>
      <Show when={p.accountsError}>
        {(e) => <div class="row micro" style="color:var(--text-danger)" title={e()}>{wording.sidebar.identitiesError(e())}</div>}
      </Show>
      <Show when={p.accounts?.managed === false}>
        <div class="row micro" title={wording.sidebar.unmanagedHint}>{wording.sidebar.unmanaged}</div>
      </Show>
      <Show when={p.accounts?.managed !== false && p.accounts && !p.accounts.accounts.length}>
        <div class="row micro ui-row" onClick={() => p.onAddAccount?.()}>{wording.sidebar.signIn}</div>
      </Show>
      <Show when={p.accounts?.managed !== false ? p.accounts : undefined} fallback={<Show when={!p.accountsError && !p.accounts}><div class="row micro">{wording.sidebar.identitiesLoading}</div></Show>}>
        {(acc) => (
          <For each={ordered(acc().accounts, p.accountsOrder ?? [])}>
            {(a, i) => {
              const u = usageOf(a);
              const busy = () => p.switching === a.number;
              const failed = () => { const e = p.switchError; return e && e.number === a.number ? e.message : null; };
              const canSwitch = () => !a.active && p.switching == null;
              return (
                <div class={`bio ${a.active ? "" : "off"}`} onDblClick={() => renamingAccount() !== a.email && canSwitch() && p.onSwitchAccount(a.number)}
                     onContextMenu={(e) => { e.preventDefault(); p.onAccountMenu(e, a); }}
                     title={a.active ? a.email : wording.sidebar.switchHint(a.email)}>
                  <div class="hd"><span class="nt"><span class="num">{String(i() + 1).padStart(2, "0")}</span><Show when={renamingAccount() === a.email} fallback={<span class="acc">{accountLabel(a)}</span>}>
                      <AccountNameInput account={a} />
                    </Show></span>
                    <Show when={a.active} fallback={<span class="tag">{busy() ? wording.sidebar.switching : ""}</span>}><span class="act"><Icon name="action.check" /> {lexicon.states.active}</span></Show></div>
                  <Show when={failed()}>{(m) => <div class="micro" style="color:var(--text-danger)" title={m()}>{wording.sidebar.switchFailed(m())}</div>}</Show>
                  <Show when={p.onReloginAccount && a.usageStatus === "relogin"}>
                    <div class="micro click" style="color:var(--text-danger)" title={wording.sidebar.reloginHint}
                         onClick={(e) => { e.stopPropagation(); p.onReloginAccount?.(a.email); }}
                         onDblClick={(e) => e.stopPropagation()}>{wording.sidebar.relogin}</div>
                  </Show>
                  <div class="bio-q">
                    <QuotaEnso pct={u.five} label="5H" />
                    <div class="bio-qs">
                      <QuotaBar none={lexicon.phrases.noData} id={`${a.email}:5H`} label="5H" pct={u.five} reset={(a.active && u.fiveReset) || ""} resetTitle={wording.sidebar.quotaReset} muted={!a.active} />
                      <QuotaBar none={lexicon.phrases.noData} id={`${a.email}:7D`} label="7D" pct={u.week} reset={(a.active && u.weekReset) || ""} resetTitle={wording.sidebar.quotaReset} muted={!a.active} />
                    </div>
                  </div>
                </div>
              );
            }}
          </For>
        )}
      </Show>
      </Reveal>
      </section>

      <SessionMap tip={tip} failed={failed()} tree={p.tree} repos={roots().filter((r) => r.kind === "repo").length} selectedPane={p.selectedPane} activity={p.activity} now={p.now} onSelectPane={p.onSelectPane} folded={mapFolded()} onFold={setMapFolded} />
      {runTipView(tip)}
    </aside>
  );
}

/** Edits an account's name in place: Enter or leaving the field saves, Esc cancels, empty brings back the default. */
function AccountNameInput(p: { account: Account }) {
  return (
    <InlineEdit class="acc acc-edit" value={accountName(p.account.email) ?? accountLabel(p.account)} spellcheck={false} blur="save"
      title="Enter to save · Esc to cancel · empty for the default name"
      onClick={(e) => e.stopPropagation()} onDblClick={(e) => e.stopPropagation()} onKeyDown={(e) => e.stopPropagation()}
      onSave={(v) => { setAccountName(p.account.email, v); setRenamingAccount(null); }} onCancel={() => setRenamingAccount(null)} />
  );
}

/** One short glow on a section header's mode badge: the theme's `pulse` effect (off: nothing, and a running one is cancelled). */
function pulseBadge(el: HTMLElement): Animation | undefined {
  if (!effectOn("pulse")) return undefined;
  // A transparent start blends like the old transparent cyan (premultiplied); the glow's colour is the theme's.
  const calm = { textShadow: "0 0 0 transparent", filter: "brightness(1)" };
  return el.animate([calm, { textShadow: `0 0 8px ${tokenValue("fx-badge-glow")}`, filter: "brightness(1.7)", offset: 0.3 }, calm], { duration: 420, easing: "ease-out" });
}

/** Chats whose last turn failed (ADR 0011): only the server says so. */
const failedPanes = (t?: Tree) => new Set(t?.roles?.filter((r) => r.failed === true).map((r) => r.pane_id));

/** What the map says of a tab: waiting for you, failed, working, stopped a short while ago, idle longer, or a plain shell. */
type MapState = "input" | "failed" | "running" | "recent" | "idle" | "shell";
function cellState(c: { panes: Pane[]; pane?: Pane; status: AgentStatus; last: number }, now: number, failed: ReadonlySet<string>): MapState {
  if (!c.pane?.agent) return "shell";
  const s = stateOf(c.status, c.panes.some((x) => failed.has(x.pane_id)));
  if (s === "run") return "running";
  if (s === "input" || s === "failed") return s;
  return c.last && now - c.last < ACTIVE_MS ? "recent" : "idle";
}
const mapWord = (s: MapState) => ({ input: lexicon.states.inputRequired, failed: lexicon.states.failed, running: lexicon.states.executing, recent: lexicon.states.active, idle: lexicon.states.standby, shell: "SHELL" })[s];

/** A count as two digits. */
const two = (n: number) => String(n).padStart(2, "0");

/** An agent that stopped less than this long ago is "active" (teal), later "idle" (dark). */
const ACTIVE_MS = 15 * 60_000;
/** The map's order and its legend's: what needs the user first. */
const MAP_STATES: MapState[] = ["input", "failed", "running", "recent", "idle", "shell"];

function SessionMap(p: { tip: RunTip; failed: ReadonlySet<string>; tree?: Tree; repos: number; selectedPane: string | null; activity?: Map<string, number>; now?: number; onSelectPane: (id: string) => void; folded: boolean; onFold: (v: boolean) => void }) {
  /** What stands where; the states below change more often. */
  const places = createMemo(() => {
    const t = p.tree;
    const inTab = new Map<string, Pane[]>();
    for (const x of t?.panes ?? []) (inTab.get(x.tab_id) ?? inTab.set(x.tab_id, []).get(x.tab_id)!).push(x);
    const spaces = new Map(t?.workspaces.map((w) => [w.workspace_id, w.label]));
    return (t?.tabs ?? []).map((tab, order) => {
      const panes = inTab.get(tab.tab_id) ?? [];
      const pane = panes.find((x) => x.agent) ?? panes[0];
      return { id: pane?.pane_id ?? tab.tab_id, tab, order, panes, pane, space: spaces.get(tab.workspace_id) };
    });
  });
  const cells = createMemo(() => {
    const act = p.activity ?? new Map<string, number>();
    const now = p.now ?? Date.now();
    return places().map((c) => ({ ...c, last: c.panes.reduce((n, x) => Math.max(n, act.get(x.pane_id) ?? 0), 0), status: c.tab.agent_status }))
      // Grouped in the legend's order; inside a group the most recent message first, then Herdr's order.
      .map((c) => ({ ...c, state: cellState(c, now, p.failed) }))
      .sort((a, b) => MAP_STATES.indexOf(a.state) - MAP_STATES.indexOf(b.state) || b.last - a.last || a.order - b.order)
      .map((c) => ({ ...c, about: (): About => ({ name: c.tab.label, state: c.state, word: mapWord(c.state), lines: [c.space,
        c.last > 0 && new Date(c.last).toLocaleString([], { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit" }), c.pane?.cwd] }) }));
  });
  const byState = createMemo(() => {
    const n: Record<MapState, number> = { running: 0, input: 0, failed: 0, recent: 0, idle: 0, shell: 0 };
    for (const c of cells()) n[c.state] += 1;
    return MAP_STATES.map((s) => ({ key: s, state: s, count: n[s], word: mapWord(s) }));
  });
  return (
    <section class={`ui-region ${p.folded ? "is-folded" : ""}`}>
      <RegionHead title={lexicon.sections.activityMatrix} seal="map" open={!p.folded} meta={two(cells().length)} hint="click to fold / unfold" onFold={() => p.onFold(!p.folded)} />
      <div class="map">
        <Reveal when={!p.folded}>
          <div>
            <div class="hd"><span><b>{two(p.repos)}</b> REPOS</span><span><b>{two(p.tree?.workspaces.length ?? 0)}</b> SPACES</span><span><b>{two(p.tree?.tabs.length ?? 0)}</b> TABS</span><span><b>{two(p.tree?.agents.length ?? 0)}</b> {lexicon.entities.agent.many}</span></div>
            <CellGrid cells={cells()} total={cells().length} label={lexicon.sections.activityMatrix} selected={p.selectedPane} tip={p.tip}
              onSelect={(id) => { if (p.tree?.panes.some((x) => x.pane_id === id)) p.onSelectPane(id); }} />
          </div>
        </Reveal>
        <Legend items={byState()} />
      </div>
    </section>
  );
}
