import { For, Show, batch, createEffect, createMemo, createSignal, on, onCleanup } from "solid-js";
import { kept } from "../kept";
import Reveal from "./Reveal";
import { serverOf } from "../servers";
import { accountLabel, usageOf, type AgentStatus, type Account, type AccountList, type GitSync, type Pane, type Tab, type Tree, type Workspace } from "../api";
import { accountName, renamingAccount, setAccountName, setRenamingAccount } from "../accountPrefs";
import {
  FOLDED_KEY, buildTree, contains, ctxPct, firstPane, isActive, loadFolded, loadMode, loadNodeModes, loadOpen, nextMode, saveMode, saveNodeModes, saveOpen, toggleFolded, waiting,
  type RepoNode, type RootNode, type SessionNode, type SpaceNode, type TabNode, type TreeMode,
} from "../tree";
import { lexicon, runState } from "../lexicon";
import { wording } from "../lexicon/copy";
import { Badge } from "../ui";

export interface SwitchError { number: number; message: string }

/** A server's part of the tree; the tree is split into these when more than one server is shown. */
export interface SidebarSection {
  id: string;
  name: string;
  /** Online, or why not (the section turns red, its tree dims). */
  error?: string | null;
  connecting?: boolean;
  tree?: Tree;
}

interface Props {
  tree?: Tree;
  accounts?: AccountList;
  /** Why the server's account list failed; shown in the Accounts block, the rest of the UI stays alive. */
  accountsError?: string | null;
  /** Name of the server (machine) whose accounts these are. */
  accountsServer?: string;
  /** "+": sign in to another account on that machine. */
  onAddAccount?: () => void;
  /** Account number of the switch in flight, null/undefined when idle. */
  switching?: number | null;
  switchError?: SwitchError | null;
  selectedPane: string | null;
  onSelectPane: (paneId: string) => void;
  onSwitchAccount: (number: number) => void;
  onRefreshAccounts: () => void;
  /** Last message/output time per pane (ms); orders the session map, newest first. */
  activity?: Map<string, number>;
  /** Clock for the map's active/idle colouring (ticks once a minute). */
  now?: number;
  /** Git behind/ahead per checkout path (UPLINK). */
  gitSync?: Record<string, GitSync>;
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
}

type Node = RootNode | TabNode;

const statusClass = (s: AgentStatus) => (s === "working" ? "w" : s === "blocked" ? "b" : s === "done" ? "d" : "");
// Only the words the dot cannot carry: working/idle are the dot alone.
const statusWord = (s: AgentStatus, shell: boolean) =>
  shell ? "SHELL" : s === "blocked" || s === "done" ? runState(s) : "";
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
  const roots = kept(() => buildTree(p.tree), "id");
  const normPath = (x: string) => x.replace(/^\\\\\?\\/, "").replace(/[\\/]+/g, "/").replace(/\/$/, "").toLowerCase();
  const gitOf = (s: SpaceNode): GitSync | undefined => {
    const path = s.workspace.worktree?.checkout_path;
    if (!path || !p.gitSync) return undefined;
    const key = Object.keys(p.gitSync).find((k) => normPath(k) === normPath(path));
    return key ? p.gitSync[key] : undefined;
  };
  const waits = createMemo(() => waiting(roots()));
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
  const MODE_LABEL: Record<TreeMode, string> = { closed: "", active: `◆ ${lexicon.states.active}`, all: "ALL" };
  // The mode badge flashes once when SESSIONS changes mode (a new badge is drawn when it appears).
  let modeBadge: HTMLElement | undefined;
  createEffect(on(mode, () => queueMicrotask(() => modeBadge?.isConnected && pulseBadge(modeBadge)), { defer: true }));
  const MODE_HINT: Record<TreeMode, string> = wording.sidebar.modeHint;
  /** Repository / worktree toggle: the section arrow (▶ closed, turned ▼ for everything), a diamond for active only. */
  const MODE_ARROW: Record<TreeMode, string> = { closed: "arr", active: "arr dia", all: "arr on" };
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
  /** Claude Code is CC; other agents their first two letters; a shell SH. */
  const kindTag = (k: string | null) => (!k ? "SH" : /claude/i.test(k) ? "CC" : k.slice(0, 2).toUpperCase());

  const SessionRow = (q: { s: SessionNode; level: "tab" | "pane"; tab: Tab }) => {
    const ctx = () => ctxPct(q.s.agent?.tokens ?? q.s.pane.tokens);
    const shell = !q.s.agent && !q.s.pane.agent;
    const word = () => statusWord(q.s.status, shell);
    return (
      <div class="ss-line">
        <div class={`ss ${q.s.id === p.selectedPane ? "sel" : ""}`}
             title={[q.s.pane.cwd, word(), ctx() !== null ? `context ${ctx()}%` : ""].filter(Boolean).join(" · ") || undefined}
             onClick={() => p.onSelectPane(q.s.id)}
             onContextMenu={(e) => { e.preventDefault(); q.level === "tab" ? p.onTabMenu(e, q.tab) : p.onPaneMenu(e, q.s.pane); }}>
          <span class={`nm ${shell ? "sh" : ""}`}>{q.level === "tab" ? q.tab.label : q.s.label}</span>
          <button class="add" title="split (pane.split)" onClick={(e) => stop(e, () => p.onSplit(q.s.id))}>+</button>
          <span class="kd">{kindTag(q.s.agentKind)}</span>
        </div>
        <span class={`ss-st ${statusClass(q.s.status)} ${shell ? "sh" : ""}`} title={word() || runState(q.s.status)} />
      </div>
    );
  };

  const TabRow = (q: { t: TabNode; m: TreeMode }) => (
    <Show when={!q.t.single} fallback={<SessionRow s={q.t.single!} level="tab" tab={q.t.tab} />}>
      <div class="ss-line">
        <div class={`ss split ${!isOpen(q.t) && q.t.sessions.some((s) => s.id === p.selectedPane) ? "sel" : ""}`}
             onClick={(e) => select(q.t, e)} onContextMenu={(e) => { e.preventDefault(); p.onTabMenu(e, q.t.tab); }}>
          <span class="nm">{q.t.tab.label}</span>
          <button class="add" title="split (pane.split)" onClick={(e) => stop(e, () => { const pane = firstPane(q.t); if (pane) p.onSplit(pane.pane_id); })}>+</button>
          <span class="kd">{q.t.sessions.length}</span>
          <button class="tg" title={isOpen(q.t) ? "collapse" : "expand"} onClick={(e) => toggle(q.t, e)}>{isOpen(q.t) ? "▾" : "▸"}</button>
        </div>
        <span class={`ss-st ${statusClass(q.t.status)}`} />
      </div>
      <Reveal when={isOpen(q.t)}>
        <div class="ss-kids"><For each={q.t.sessions}>{(s) => <Reveal when={shows(q.m, s)}><SessionRow s={s} level="pane" tab={q.t.tab} /></Reveal>}</For></div>
      </Reveal>
    </Show>
  );

  const SpaceRow = (q: { s: SpaceNode; repo?: RepoNode }) => {
    const m = () => spaceMode(q.s, q.repo);
    return (
      <div class="wt-grp">
        <div class={`wt-hd ${m() === "closed" && contains(q.s, p.selectedPane) ? "sel" : ""}`}
             title={q.s.workspace.worktree?.checkout_path ?? undefined}
             onClick={(e) => selectSpace(q.s, m(), e)} onContextMenu={(e) => { e.preventDefault(); p.onWorkspaceMenu(e, q.s.workspace); }}>
          <span class="wt-tab">
            <span class={`wt-dia ${isActive(q.s) ? "on" : ""}`} />
            <span class="nm">{q.s.workspace.worktree?.branch ?? q.s.workspace.label}</span>
            <Show when={q.s.root}><Badge size="compact" title="primary checkout">ROOT</Badge></Show>
            <Show when={q.s.linked}><Badge size="compact" title="linked worktree">⎇</Badge></Show>
          </span>
          <Show when={gitOf(q.s)}>{(g) => (
            <>
              <Show when={g().behind}><span class="git behind" title={`${g().behind} commit(s) behind ${g().upstream ?? "upstream"} · right-click → PULL`}>↓{g().behind}</span></Show>
              <Show when={g().ahead}><span class="git ahead" title={`${g().ahead} commit(s) ahead of ${g().upstream ?? "upstream"}`}>↑{g().ahead}</span></Show>
            </>
          )}</Show>
          <span class="wt-line" />
          <span class="wt-cnt">{String(q.s.tabs.length).padStart(2, "0")}</span>
          <button class="tg" title={MODE_HINT[m()]} onClick={(e) => cycleNode(q.s.id, m(), e)}><i class={MODE_ARROW[m()]} /></button>
        </div>
        <Reveal when={m() !== "closed"}>
          <div class="wt-body">
            <For each={q.s.tabs}>{(t) => <Reveal when={shows(m(), t)}><TabRow t={t} m={m()} /></Reveal>}</For>
            <Reveal when={m() === "active" && !isActive(q.s)}><div class="micro wt-none">{wording.sidebar.none}</div></Reveal>
            <button class="tr-btn ses ss-new" title={wording.sidebar.newRunHint} onClick={(e) => stop(e, () => p.onNewTab(q.s.id))}><span class="nl">{wording.sidebar.newRun}</span></button>
          </div>
        </Reveal>
      </div>
    );
  };

  const RepoRow = (q: { r: RepoNode }) => {
    const m = () => repoMode(q.r);
    return (
      <div class="rp">
        <div class={`rp-hd ${m() === "closed" && contains(q.r, p.selectedPane) ? "sel" : ""}`} title={MODE_HINT[m()]}
             onClick={(e) => cycleNode(q.r.id, m(), e)} onContextMenu={(e) => { e.preventDefault(); p.onRepoMenu?.(e, q.r); }}>
          <i class="rp-ac tl" /><i class="rp-ac br" /><i class="rp-dash t" /><i class="rp-dash b" />
          <span class="nm">{q.r.label}</span>
          <span class="cnt">{q.r.spaces.length}·{q.r.agents}</span>
          <button class="tg" title={MODE_HINT[m()]} onClick={(e) => cycleNode(q.r.id, m(), e)}><i class={MODE_ARROW[m()]} /></button>
        </div>
        <Reveal when={m() !== "closed"}>
          <div class="rp-body">
            <For each={q.r.spaces}>{(s) => <Reveal when={shows(m(), s)}><SpaceRow s={s} repo={q.r} /></Reveal>}</For>
            <button class="tr-btn wt" title="new worktree in this repo (worktree.create)" onClick={(e) => stop(e, () => newWorktree(q.r))}><span class="tab">+ New worktree</span><span class="ln" /></button>
          </div>
        </Reveal>
      </div>
    );
  };

  const Roots = (q: { roots: RootNode[] }) => (
    <For each={q.roots}>{(r) => <Reveal when={seen(r)}>{r.kind === "repo" ? <RepoRow r={r} /> : <SpaceRow s={r} />}</Reveal>}</For>
  );

  return (
    <aside class="side">
      <div class="plate-row">
        <SectionHead label={lexicon.sections.runs} open={mode() !== "closed"} badge={MODE_LABEL[mode()]} badgeRef={(el) => (modeBadge = el)} title={MODE_HINT[mode()]} onClick={cycleMode} />
        <Reveal when={mode() === "closed"} as="menu">
          <div class="fold-stats" onClick={cycleMode}>
            <span class="y"><b>{totals().repos}</b> repo</span><span class="g"><b>{totals().spaces}</b> worktree</span><span class="d"><b>{totals().sessions}</b> {wording.sidebar.runWord}</span>
            <Show when={waits().length}><span class="o"><b>{waits().length}</b> {wording.sidebar.waitingWord}</span></Show>
          </div>
        </Reveal>
      </div>
      <Reveal when={mode() !== "closed"}>

      <Reveal when={waits().length > 0}>
        <div class="pin">
          <div class="pl"><span>{wording.sidebar.waiting(waits().length)}</span><span>F2 ↵</span></div>
          <For each={waits()}>
            {(w) => {
              const i = w.path.lastIndexOf(" / ");
              return (
                <div class={`row ${w.session.id === p.selectedPane ? "sel" : ""}`} onClick={() => p.onSelectPane(w.session.id)}
                     onContextMenu={(e) => { e.preventDefault(); p.onPaneMenu(e, w.session.pane); }}>
                  <span class="st b" />
                  <span class="nm"><span class="path">{i >= 0 ? w.path.slice(0, i + 3) : ""}</span>{i >= 0 ? w.path.slice(i + 3) : w.path}</span>
                  <span class="kind">{w.session.agentKind?.toUpperCase() ?? ""}</span>
                </div>
              );
            }}
          </For>
        </div>
      </Reveal>

      <Show when={!p.empty} fallback={p.empty?.() as never}>
      <Show when={p.tree} fallback={<div class="row micro">{wording.sidebar.connecting}</div>}>
        <Reveal when={mode() === "active" && !roots().some(isActive)}><div class="row micro">{wording.sidebar.none}</div></Reveal>
        <Show when={(p.sections?.length ?? 0) > 1} fallback={
          <div class="tree"><Roots roots={roots()} />
            <button class="tr-btn repo" title="open a repository (new space)" onClick={() => p.onNewRepo()}><span class="ln" /><span class="acc" /><span class="tab">+ Open repository</span><span class="ln" /></button>
          </div>}>
          <div class="tree">
            <For each={p.sections?.map((s) => s.id)}>{(id) => {
              const sec = createMemo<SidebarSection>((prev) => p.sections?.find((s) => s.id === id) ?? prev, { id, name: id });
              const secRoots = kept(() => buildTree(sec().tree), "id");
              const panes = () => sec().tree?.panes.length ?? 0;
              return (
                <div class={`srv-sec ${sec().error ? "down" : ""}`}>
                  <div class="row srv" title={`${sec().error ?? sec().name} · click to ${srvFolded()[id] ? "unfold" : "fold"}`} onClick={(e) => foldServer(id, e)}>
                    <button class="car cy" title={srvFolded()[id] ? "expand" : "collapse"} aria-expanded={!srvFolded()[id]} onClick={(e) => foldServer(id, e)}>{srvFolded()[id] ? "▸" : "▾"}</button>
                    <span class={`dot ${sec().error ? "bad" : sec().connecting ? "wait" : "ok"}`} aria-hidden="true" />
                    <span class="nm">{sec().name.toUpperCase()}</span>
                    <Show when={sec().error}><Badge tone="warning">{lexicon.states.offline}</Badge></Show>
                    <button class="add" title={`open a repository on ${sec().name}`} onClick={(e) => stop(e, () => p.onNewRepo(id))}>+</button>
                    <span class="cnt">{panes()}</span>
                  </div>
                  <Reveal when={!srvFolded()[id]}>
                    <div class="srv-body" inert={!!sec().error} aria-disabled={!!sec().error}>
                      <Roots roots={secRoots()} />
                      <Show when={!secRoots().length && !sec().error}><div class="row micro">no spaces · + opens a repository</div></Show>
                      <button class="tr-btn repo" title={`open a repository on ${sec().name}`} onClick={() => p.onNewRepo(id)}><span class="ln" /><span class="acc" /><span class="tab">+ Open repository</span><span class="ln" /></button>
                    </div>
                  </Reveal>
                </div>
              );
            }}</For>
          </div>
        </Show>
        <div class="lg tree-lg"><span class="y">REPO</span><span class="g">WORKTREE</span><span class="d">{lexicon.entities.run.one}</span><span class="sh">SHELL</span></div>
      </Show>
      </Show>
      </Reveal>

      <div class="plate-row" style="margin-top:14px">
        <SectionHead label={lexicon.sections.identities} open={!accountsFolded()} title={wording.sidebar.identitiesHint(p.accountsServer)} onClick={() => setAccountsFolded(!accountsFolded())} />
      </div>
      <Show when={p.accountsServer}>{(name) => <div class="micro acc-where" title={wording.sidebar.identitiesWhere}>ON {name().toUpperCase()}</div>}</Show>
      <Reveal when={accountsFolded() && p.accounts}>
        {(acc) => {
          const active = () => acc().accounts.find((a) => a.active);
          const u = () => (active() ? usageOf(active()!) : null);
          return (
            <div class="bio fold" onClick={() => setAccountsFolded(false)} title={active()?.email ?? ""}>
              <div class="tm-name"><span class="acc">{active() ? accountLabel(active()!) : "—"}</span></div>
              <div class="tm-q">
                <Quota compact id={`${active()?.email ?? ""}:5H:fold`} label="5H" pct={u()?.five ?? null} />
                <Quota compact id={`${active()?.email ?? ""}:7D:fold`} label="7D" pct={u()?.week ?? null} />
              </div>
            </div>
          );
        }}
      </Reveal>
      <Reveal when={!accountsFolded()}>
      <Show when={p.accountsError}>
        {(e) => <div class="row micro" style="color:var(--red)" title={e()}>{wording.sidebar.identitiesError(e())}</div>}
      </Show>
      <Show when={p.accounts?.managed === false}>
        <div class="row micro" title={wording.sidebar.unmanagedHint}>{wording.sidebar.unmanaged}</div>
      </Show>
      <Show when={p.accounts?.managed !== false && p.accounts && !p.accounts.accounts.length}>
        <div class="row micro click" onClick={() => p.onAddAccount?.()}>{wording.sidebar.signIn}</div>
      </Show>
      <Show when={p.accounts?.managed !== false ? p.accounts : undefined} fallback={<Show when={!p.accountsError && !p.accounts}><div class="row micro">{wording.sidebar.identitiesLoading}</div></Show>}>
        {(acc) => (
          <For each={acc().accounts}>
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
                    <Show when={a.active} fallback={<span class="tag">{busy() ? wording.sidebar.switching : ""}</span>}><span class="act">◆ {lexicon.states.active}</span></Show></div>
                  <Show when={failed()}>{(m) => <div class="micro" style="color:var(--red)" title={m()}>{wording.sidebar.switchFailed(m())}</div>}</Show>
                  <Quota id={`${a.email}:5H`} label="5H" pct={u.five} reset={a.active ? (u.fiveReset ?? "--") : ""} />
                  <Quota id={`${a.email}:7D`} label="7D" pct={u.week} reset={a.active ? (u.weekReset ?? "--") : ""} />
                </div>
              );
            }}
          </For>
        )}
      </Show>
      <Show when={p.onAddAccount && p.accounts?.managed !== false && p.accounts?.accounts.length}>
        <button class="tr-btn repo cy" title={wording.sidebar.addIdentityHint} onClick={() => p.onAddAccount?.()}><span class="ln" /><span class="acc" /><span class="tab">{wording.sidebar.addIdentity}</span><span class="ln" /></button>
      </Show>
      </Reveal>

      <SessionMap tree={p.tree} repos={roots().filter((r) => r.kind === "repo").length} selectedPane={p.selectedPane} activity={p.activity} now={p.now} onSelectPane={p.onSelectPane} folded={mapFolded()} onFold={setMapFolded} />
    </aside>
  );
}

/** Edits an account's name in place: Enter or leaving the field saves, Esc cancels, empty brings back the default. */
function AccountNameInput(p: { account: Account }) {
  let done = false;
  const finish = (value: string | null) => {
    if (done) return;
    done = true;
    if (value !== null) setAccountName(p.account.email, value);
    setRenamingAccount(null);
  };
  return (
    <input class="acc acc-edit" value={accountName(p.account.email) ?? accountLabel(p.account)} spellcheck={false}
      title="Enter to save · Esc to cancel · empty for the default name"
      ref={(el) => setTimeout(() => { el.focus(); el.select(); })}
      onClick={(e) => e.stopPropagation()} onDblClick={(e) => e.stopPropagation()}
      onKeyDown={(e) => { e.stopPropagation(); if (e.key === "Enter") finish(e.currentTarget.value); else if (e.key === "Escape") finish(null); }}
      onBlur={(e) => finish(e.currentTarget.value)} />
  );
}

/** A section header (SESSIONS, ACCOUNTS, SESSION MAP): title, then at the right the
 *  mode badge (open only) and the fold arrow; the same size in every state. */
function SectionHead(p: { label: string; open: boolean; badge?: string; badgeRef?: (el: HTMLElement) => void; title: string; style?: string; onClick: () => void }) {
  return (
    <div class="plate click sec" title={p.title} style={p.style} onClick={() => p.onClick()}>
      <span class="sh-t">{p.label}</span>
      <Show when={p.open && p.badge}>{(b) => <><span class="md" ref={(el) => p.badgeRef?.(el)}>{b()}</span><i class="sh-div" /></>}</Show>
      <i class={p.open ? "arr on" : "arr"} /><span class="sh-scan" />
    </div>
  );
}

/** One short glow on a section header's mode badge; nothing under reduced motion. */
function pulseBadge(el: HTMLElement) {
  if (reducedMotion()) return;
  const calm = { textShadow: "0 0 0 rgba(103,224,227,0)", filter: "brightness(1)" };
  el.animate([calm, { textShadow: "0 0 8px rgba(103,224,227,.95)", filter: "brightness(1.7)", offset: 0.3 }, calm], { duration: 420, easing: "ease-out" });
}

/** Segments in a usage bar; a segment is lit once usage reaches it. */
const QUOTA_SEGS = 40;
/** Usage colour: cyan to 39 %, green to 69 %, yellow to 89 %, red from 90 %. */
const quotaTier = (pct: number) => (pct >= 90 ? "q3" : pct >= 70 ? "q2" : pct >= 40 ? "q1" : "q0");

/** Per bar (account + window): its random breathing rhythm and the last value shown. A card is
 *  rebuilt when new figures arrive, so this keeps the rhythm going and lets the bar move from the
 *  old value to the new one instead of jumping. */
const quotaState = new Map<string, { born: number; breath: number; lit: number }>();
/** How hard a glitch frame hits: ranges for channel offset (px) and opacity, number of torn
 *  bands, tear offset (px), chance and size of a smear, number of blocks. */
interface GlitchLevel { ch: [number, number]; chOp: [number, number]; tears: [number, number]; tear: [number, number]; smear: number; smearMax: number; blocks: [number, number] }
const GLITCH_YELLOW: GlitchLevel = { ch: [1, 3], chOp: [0.4, 0.7], tears: [1, 3], tear: [2, 7], smear: 0.2, smearMax: 1.4, blocks: [0, 2] };
const GLITCH_RED: GlitchLevel = { ch: [2, 5], chOp: [0.6, 0.95], tears: [3, 6], tear: [4, 14], smear: 0.4, smearMax: 1.9, blocks: [2, 5] };
const pickOf = <T,>(xs: T[]) => xs[Math.floor(Math.random() * xs.length)];
const reducedMotion = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
const rand = (lo: number, hi: number) => lo + Math.random() * (hi - lo);

/** Segments in the compact bar of the folded accounts block. */
const QUOTA_SEGS_COMPACT = 16;

/** `reset`: the active account shows when the window resets, in a column right of the figure ("" keeps the column empty).
 *  `compact`: the folded block's small bar — label and figure above, fewer and smaller segments, effects scaled down. */
function Quota(p: { id: string; label: string; pct: number | null; reset?: string; compact?: boolean }) {
  const segs = p.compact ? QUOTA_SEGS_COMPACT : QUOTA_SEGS;
  // Glitch offsets in px scale with the bar; the CSS scales glow and scan.
  const amp = p.compact ? 0.5 : 1;
  const st = quotaState.get(p.id) ?? { born: performance.now() - rand(0, 7000), breath: rand(0, 1), lit: 0 };
  quotaState.set(p.id, st);
  const target = () => (p.pct == null ? 0 : Math.min(segs, Math.ceil((p.pct * segs) / 100)));
  const tier = () => quotaTier(p.pct ?? 0);
  // Start from what was shown last and move to the new value on the next frame.
  const [lit, setLit] = createSignal(st.lit);
  const [from, setFrom] = createSignal(st.lit);
  createEffect(on(target, (t) => {
    const raf = requestAnimationFrame(() => { setFrom(lit()); setLit(t); st.lit = t; });
    onCleanup(() => cancelAnimationFrame(raf));
  }));
  // Fill left to right, empty right to left, the whole move within 400 ms.
  const delay = (k: number) => {
    const a = from(), b = lit();
    if (a === b) return "0ms";
    const step = 150 / Math.abs(b - a);
    return `${Math.max(0, b > a ? (k - a) * step : (a - 1 - k) * step)}ms`;
  };
  // Breathing: each bar its own period inside its zone's range, phase kept across rebuilds.
  const breath = () => {
    const [lo, hi] = tier() === "q0" ? [5, 7] : [3, 5];
    const dur = lo + st.breath * (hi - lo);
    const phase = ((performance.now() - st.born) / 1000) % dur;
    return { "--bd": `${dur.toFixed(2)}s`, "--bdl": `${(-phase).toFixed(2)}s`, "--lw": `${(lit() / segs) * 100}%`, "--segs": segs };
  };
  // Glitch: a damaged digital signal, frame by frame (35–60 ms, hard cuts, no easing):
  // red/cyan channels slip on their own, bands of the lit part are torn sideways, some
  // stretched (smear), and short contrasting blocks flash. Every frame is new; when the
  // burst ends the bar is back at once. Yellow and red share it with different strength.
  let gx!: HTMLSpanElement;
  let red!: HTMLSpanElement;
  let cyan!: HTMLSpanElement;
  const slices: HTMLSpanElement[] = [];
  const blocks: HTMLSpanElement[] = [];
  const calm = () => { gx.style.display = "none"; };
  const frame = (g: GlitchLevel) => {
    gx.style.display = "";
    const lw = (lit() / segs) * 100;
    const band = (minH: number, maxH: number) => {
      const top = rand(-5, 90), h = rand(minH, maxH);
      return [top, Math.max(0, 100 - top - h)];
    };
    // channels: independent offsets, their own bands
    for (const [ch, sign] of [[red, -1], [cyan, 1]] as const) {
      if (Math.random() < 0.15) { ch.style.opacity = "0"; continue; }
      const [t, b] = Math.random() < 0.5 ? [0, 0] : band(30, 80);
      ch.style.clipPath = `inset(${t}% ${100 - lw}% ${b}% 0)`;
      ch.style.transform = `translate(${(sign * amp * rand(g.ch[0], g.ch[1])).toFixed(1)}px,${(amp * rand(-1, 1)).toFixed(1)}px)`;
      ch.style.opacity = rand(g.chOp[0], g.chOp[1]).toFixed(2);
    }
    // tears and smears over a large part of the lit bar
    const active = Math.round(rand(g.tears[0], g.tears[1]));
    slices.forEach((sl, n) => {
      if (n >= active) { sl.style.opacity = "0"; return; }
      const [t, b] = band(12, 45);
      const from = rand(0, lw * 0.5), to = rand(Math.max(from + 10, lw * 0.5), lw);
      sl.style.clipPath = `inset(${t.toFixed(0)}% ${(100 - to).toFixed(1)}% ${b.toFixed(0)}% ${from.toFixed(1)}%)`;
      const dx = (Math.random() < 0.5 ? -1 : 1) * amp * rand(g.tear[0], g.tear[1]);
      const smear = Math.random() < g.smear ? rand(1.15, g.smearMax) : 1;
      sl.style.transformOrigin = `${rand(from, to).toFixed(0)}% 50%`;
      sl.style.transform = `translateX(${dx.toFixed(1)}px) scaleX(${smear.toFixed(2)})`;
      sl.style.color = Math.random() < 0.75 ? "var(--q)" : pickOf(["#FF0033", "#00F0FF", "#fff"]);
      sl.style.opacity = rand(0.75, 1).toFixed(2);
    });
    // block artifacts
    const nb = Math.round(rand(g.blocks[0], g.blocks[1]));
    blocks.forEach((bl, n) => {
      if (n >= nb) { bl.style.opacity = "0"; return; }
      bl.style.left = `${rand(0, Math.max(0, lw - 4)).toFixed(1)}%`;
      bl.style.width = `${rand(2, 14).toFixed(1)}%`;
      bl.style.top = `${rand(0, 75).toFixed(0)}%`;
      bl.style.height = `${rand(12, 40).toFixed(0)}%`;
      bl.style.background = pickOf(["#fff", "var(--q)", "#00F0FF", "#FF0033", "#0b0609"]);
      bl.style.opacity = rand(0.6, 1).toFixed(2);
    });
  };
  let timer = 0;
  const burst = (ms: number, level: GlitchLevel) => {
    const end = performance.now() + ms;
    const step = () => {
      if (performance.now() >= end) { calm(); schedule(); return; }
      frame(level);
      timer = window.setTimeout(step, Math.min(rand(35, 60), Math.max(16, end - performance.now())));
    };
    step();
  };
  // Yellow: a pause of 2–5 s, then 100–150 ms; red: 1–4 s, then 150–200 ms; all at random.
  const schedule = () => {
    const t = tier();
    if ((t !== "q2" && t !== "q3") || reducedMotion()) { timer = window.setTimeout(schedule, 5000); return; }
    const [lo, hi, dlo, dhi, level] = t === "q2" ? [2000, 5000, 100, 150, GLITCH_YELLOW] as const : [1000, 4000, 150, 200, GLITCH_RED] as const;
    timer = window.setTimeout(() => burst(rand(dlo, dhi), level), rand(lo, hi));
  };
  schedule();
  onCleanup(() => clearTimeout(timer));
  return (
    <div class={p.compact ? "qrow cmp" : "qrow"}>
      <span class="lb">{p.label}</span>
      <span class={`seg ${tier()}`} style={breath()}>
        <span class="glow" />
        <For each={Array.from({ length: segs }, (_, k) => k)}>{(k) => <i class={k < lit() ? "on" : ""} style={{ "transition-delay": delay(k) }} />}</For>
        <span class="scan" />
        <span class="q-gx" ref={gx} style={{ display: "none" }}>
          <span class="q-ch q-red" ref={red} />
          <span class="q-ch q-cyan" ref={cyan} />
          <For each={Array.from({ length: 6 })}>{() => <span class="q-sl" ref={(el) => slices.push(el)} />}</For>
          <For each={Array.from({ length: 5 })}>{() => <span class="q-bk" ref={(el) => blocks.push(el)} />}</For>
        </span>
      </span>
      <span class={`pc ${tier()}`}>{p.pct != null ? `${p.pct}%` : "--"}</span>
      <Show when={p.reset !== undefined}><span class="rs" title={wording.sidebar.quotaReset}>{p.reset ? `↻ ${p.reset}` : ""}</span></Show>
    </div>
  );
}

/** red = working · yellow = waiting for you · teal = stopped recently · dark = idle · outline = shell. */
function cellClass(c: { pane?: Pane; status: AgentStatus; last: number }, now: number): string {
  if (!c.pane?.agent) return "";
  if (c.status === "working") return "w";
  if (c.status === "blocked") return "b";
  return c.last && now - c.last < ACTIVE_MS ? "a" : "i";
}

/** A count as two digits, as the session map's header shows it. */
const two = (n: number) => String(n).padStart(2, "0");

/** An agent that stopped less than this long ago is "active" (teal), later "idle" (dark). */
const ACTIVE_MS = 15 * 60_000;
/** Session map order: the legend's, left to right. */
const CELL_RANK: Record<string, number> = { w: 0, b: 1, a: 2, i: 3, "": 4 };

function SessionMap(p: { tree?: Tree; repos: number; selectedPane: string | null; activity?: Map<string, number>; now?: number; onSelectPane: (id: string) => void; folded: boolean; onFold: (v: boolean) => void }) {
  const cells = () => {
    const t = p.tree;
    if (!t) return [];
    const act = p.activity ?? new Map<string, number>();
    const now = p.now ?? Date.now();
    return t.tabs.map((tab, order) => {
      const panes = t.panes.filter((x) => x.tab_id === tab.tab_id);
      const agent = panes.find((x) => x.agent);
      const ws = t.workspaces.find((w) => w.workspace_id === tab.workspace_id);
      const last = Math.max(0, ...panes.map((x) => act.get(x.pane_id) ?? 0));
      return { tab, order, last, pane: agent ?? panes[0], status: tab.agent_status, title: `${ws?.label ?? ""} / ${tab.label}` };
    })
      // Grouped in the legend's order (working, waiting, active, idle, shell);
      // inside a group the most recent message first, then Herdr's order.
      .map((c) => ({ ...c, cls: cellClass(c, now) }))
      .sort((a, b) => CELL_RANK[a.cls] - CELL_RANK[b.cls] || b.last - a.last || a.order - b.order);
  };
  // Folded: the same cells grouped by state, as counts.
  const byState = createMemo(() => {
    const n: Record<string, number> = { w: 0, b: 0, a: 0, i: 0, "": 0 };
    for (const c of cells()) n[c.cls] += 1;
    return n;
  });
  return (
    <>
      <div class="plate-row">
        <SectionHead label={lexicon.sections.activityMatrix} open={!p.folded} title="click to fold / unfold" style="margin-top:14px" onClick={() => p.onFold(!p.folded)} />
        <Reveal when={p.folded} as="menu">
          <div class="fold-stats map-stats" style="margin-top:14px" onClick={() => p.onFold(false)}>
            <span class="r"><b>{byState().w}</b> {wording.sidebar.map.executing}</span><span class="y"><b>{byState().b}</b> {wording.sidebar.map.input}</span><span class="t"><b>{byState().a}</b> {wording.sidebar.map.active}</span><span class="m"><b>{byState().i}</b> {wording.sidebar.map.standby}</span><span><b>{byState()[""]}</b> shell</span>
          </div>
        </Reveal>
      </div>
      <Reveal when={!p.folded}>
      <div class="map">
        <div class="hd"><span class="y">{two(p.repos)} REPOS</span><span class="g">{two(p.tree?.workspaces.length ?? 0)} SPACES</span><span class="t">{two(p.tree?.tabs.length ?? 0)} TABS</span><span class="t">{two(p.tree?.agents.length ?? 0)} {lexicon.entities.daemon.many}</span></div>
      <div class="cells">
        <For each={cells()}>
          {(c) => (
            <b class={`${c.cls} ${c.pane?.pane_id === p.selectedPane ? "cur" : ""}`}
               title={`${c.title}${c.last ? ` · ${new Date(c.last).toLocaleString([], { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit" })}` : ""}`} onClick={() => c.pane && p.onSelectPane(c.pane.pane_id)} />
          )}
        </For>
      </div>
      <div class="lg"><span class="r">{lexicon.states.executing}</span><span class="y">{lexicon.states.inputRequired}</span><span class="t">{lexicon.states.active}</span><span class="m">{lexicon.states.standby}</span><span class="sh">SHELL</span></div>
      </div>
      </Reveal>
    </>
  );
}
