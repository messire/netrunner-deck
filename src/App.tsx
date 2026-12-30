import { batch, createEffect, createMemo, createResource, createSignal, on, For, onCleanup, onMount, Show, untrack } from "solid-js";
import Reveal from "./components/Reveal";
import { getCurrentWindow, inTauri } from "./tauri";
import { api, type AgentStatus, type HarnessItem, type HarnessRepo, type ArchiveEntry, type Hack, type RepoGroup, type Tree, type AccountList, type Tab, type Pane, type Workspace, type Account, type TreeAction, type ActionOptions, UNMANAGED, usageOf, accountLabel } from "./api";
import { accountsOf, afterFailure, answered, sameServer, type KeptAccounts } from "./accounts";
import { accountsMode, localAutoSwitch, markMigrated, migrationFor, nextAccount, setLocalAutoSwitch, setRenamingAccount, settingsOf, switchNotice, type AutoSwitch } from "./accountPrefs";
import Sidebar, { type NodeNote, type SidebarSection, type SwitchError } from "./components/Sidebar";
import type { MainRetry } from "./components/Orchestrators";
import ServerMenu, { dotOf, type Scope } from "./components/ServerMenu";
import Prefs, { type AccountPage } from "./components/Prefs";
import { connectedServers, LEGACY_SERVERS, migrateKey, offeredServers, serverOf, type ServersView } from "./servers";
import { alertsOf, isTheirs, loadNotify, notifyText, saveNotify, shouldNotify, transitions, type Alert, type NotifyKind, type NotifySettings } from "./notify";
import { agentStatus } from "./agent";
import doneSound from "./assets/sounds/done.mp3";
import requestSound from "./assets/sounds/request.mp3";
import { defaultsParams, loadChatDefaults, newPanes, saveChatDefaults, type ChatDefaults } from "./chatDefaults";
import { tagId } from "./servers";
import { belongsTo, homeOf, shownServers, sourceError, sourcesOf } from "./sources";
import TabBar, { Clock, Pulse } from "./components/TabBar";
import TerminalView from "./components/TerminalView";
import ChatView from "./components/ChatView";
import { isHeadlessAgent } from "./agent";
import SignInCard from "./components/SignInCard";
import { agentOf, nodes } from "./nodeStore";
import { NotConfirmed, laneFault, markOfNode, polled, type LaneInfo } from "./node";
import KeyBar from "./components/KeyBar";
import { RebootDialog, Warn, type Rigs } from "./components/RigControl";
import { installOnRig, needsReboot, rebootRig, UpdatePostponed, type RigInfo, type RigPhase } from "./rig";
import { loadChannel, needsChannel, nodeOffer, saveChannel, type Channel, type DeckUpdate } from "./updates";
import type { Updates } from "./components/Updates";
import { buildLine } from "./build";
import ContextMenu, { type MenuItem, type MenuState } from "./components/ContextMenu";
import TransferDialog, { type TransferState } from "./components/TransferDialog";
import { exportParams, harnessDone, harnessRel, harnessRemoval, inPlace, machineOf, removeParams, repoOf, type Plan, type TBranch, type TRepo } from "./transfer";
import HarnessTransferDialog, { type HarnessPick } from "./components/HarnessTransferDialog";
import { ended, reasonOf, runTransfer, sleep, waitJob, type Transferred } from "./jobs";
import { buildTree, leadOf, type RepoNode } from "./tree";
import { createDeckTree } from "./deckTree";
import { createLiveKeep, type LiveKeep } from "./liveTree";
import { createNewsTeller, type Item } from "./newsTeller";
import { createMtimeReads } from "./mtimeReads";
import Palette, { type PaletteItem } from "./components/Palette";
import ArchiveView from "./components/ArchiveView";
import TelemetryView from "./components/TelemetryView";
import PromptBox from "./components/PromptBox";
import NewTabBox, { type TabKind } from "./components/NewTabBox";
import QuickHacks from "./components/QuickHacks";
import type { CatalogPick } from "./components/CatalogView";
import SideDock from "./components/SideDock";
import Tasks from "./components/Tasks";
import Constructs, { MoveBox, type MainChat } from "./components/Constructs";
import { createConstructs } from "./constructStore";
import { orch } from "./orchPart";
import { taskNews, taskNote } from "./taskRules";
import { createTasks } from "./taskStore";
import { news, noteOf } from "./decisions";
import { STRIP, adoptDock, daemonsWidth, dock, liesOver, setDock, showTasksTab } from "./dock";
import NewRepoBox, { type KnownRepo } from "./components/NewRepoBox";
import NewWorktreeBox from "./components/NewWorktreeBox";
import HarnessView from "./components/HarnessView";
import UplinkView from "./components/UplinkView";
import { harnessRepos } from "./harness";
import { HACKS_VIEW_KEY, hackItemIn, hacksViewOf, moveHack, transferHack, withIcon, type HacksView } from "./quickhacks";
import { IconPalette } from "./components/HackIcon";
import { createLatestGate } from "./latest";
import { debounceTrailing, outputPaneOf, routeEvent } from "./events";
import { agentName, commands, hotkeyOf, nextBlockedPane, searchWords, type Command } from "./actions";
import { lexicon } from "./lexicon";
import { wording } from "./lexicon/copy";
import { nativeError } from "./lexicon/native";
import { LEGACY_SEARCH } from "./lexicon/terms";
import { Button, Dialog, focusSoon } from "./ui";
import { createOnce } from "./once";
import { syncAfter, type SyncTable } from "./gitSync";
import { cardOf, linkedBot, placed, plain } from "./constructs";
import { backTo, follow, isMarked, loadMarks, paneName, saveMarks, shownPane, toggleMark, visit, type Bookmark } from "./nav";

/** UI-only preferences in the webview's storage; never session state (that lives in Herdr). */
function remembered(key: string): string | null {
  try { return localStorage.getItem(key); } catch { return null; }
}
function remember(key: string, value: string | null) {
  try { if (value === null) localStorage.removeItem(key); else localStorage.setItem(key, value); } catch { /* storage unavailable */ }
}

function loadActivity(): Map<string, number> {
  try { return new Map(Object.entries(JSON.parse(remembered("deck.activity") ?? "{}") as Record<string, number>)); } catch { return new Map(); }
}
function saveActivity(m: Map<string, number>) {
  // Keep it bounded: the 200 most recent panes.
  const top = [...m.entries()].sort((a, b) => b[1] - a[1]).slice(0, 200);
  remember("deck.activity", JSON.stringify(Object.fromEntries(top)));
}

const SIDE_MIN = 320;
/** Panel widths (px): both side panels share the minimum and may grow to a third of the window — three open panels split it evenly. */
function clampSide(px: number) { return Math.max(SIDE_MIN, Math.min(px, Math.floor(window.innerWidth / 3))); }

export default function App() {
  const [sideWidth, setSideWidth] = createSignal(clampSide(Number(remembered("deck.sideWidth")) || SIDE_MIN));
  const startSideDrag = (e: PointerEvent) => {
    e.preventDefault();
    const move = (ev: PointerEvent) => setSideWidth(clampSide(ev.clientX));
    const up = () => { window.removeEventListener("pointermove", move); window.removeEventListener("pointerup", up); remember("deck.sideWidth", String(sideWidth())); };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };
  // The QUICKHACKS panel resizes from its left edge under the same limits.
  const [hacksWidthRaw, setHacksWidthRaw] = createSignal(clampSide(Number(remembered("deck.hacksWidth")) || SIDE_MIN));
  const startHacksDrag = (e: PointerEvent) => {
    e.preventDefault();
    const move = (ev: PointerEvent) => setHacksWidthRaw(clampSide(window.innerWidth - STRIP - ev.clientX));
    const up = () => { window.removeEventListener("pointermove", move); window.removeEventListener("pointerup", up); remember("deck.hacksWidth", String(hacksWidthRaw())); };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };
  onMount(() => { const onResize = () => { setSideWidth((w) => clampSide(w)); setHacksWidthRaw((w) => clampSide(w)); }; window.addEventListener("resize", onResize); onCleanup(() => window.removeEventListener("resize", onResize)); });
  const [selectedPane, setSelectedPaneRaw] = createSignal<string | null>(remembered("deck.selectedPane"));
  const setSelectedPane = (id: string | null) => { setSelectedPaneRaw(id); remember("deck.selectedPane", id); };
  // Panes the user switched to the raw terminal (chat is the default for a
  // pane with a Claude session). Per pane, forgotten with the pane.
  const [termPanes, setTermPanes] = createSignal<Set<string>>(new Set());
  const setPaneView = (id: string, view: "chat" | "term") =>
    setTermPanes((s) => { const n = new Set(s); if (view === "term") n.add(id); else n.delete(id); return n; });
  /** The pane runs Claude Code headless (`deck-server agent`): it is only ever a chat. */
  /** `herdr` or `deck-server` for a connected server id. */
  function serverKind(id: string | null) { return id === null ? undefined : servers()?.servers.find((s) => s.id === id)?.kind; }
  // Every pane of a deck-server is a headless Claude chat (docs/adr/0004): decided by the
  // server, not by the agent label, which a fresh pane reports only once its host is up.
  const headless = (id: string) => isHeadlessAgent(treeIndex().panes.get(id)?.agent) || serverKind(serverOf(id)) === "deck-server";
  /** The Claude session id behind a pane: a headless pane's record says it, otherwise Herdr's `agent_session`. */
  const claudeSession = (id: string) => {
    const x = treeIndex().panes.get(id);
    const s = x?.agent_session;
    // Headless: the session's own record, else what the server recorded for the pane.
    if (x && headless(id)) return agentOf(id)?.sessionId ?? (s?.kind === "id" && s.value ? s.value : null);
    return x && (x.agent ?? "").toLowerCase().includes("claude") && s?.kind === "id" && s.value ? s.value : null;
  };
  // PREFERENCES › CHAT: a chat that opens on a deck-server gets the default
  // model and mode once, as soon as its session takes them.
  const [chatDefaults, setChatDefaults] = createSignal<ChatDefaults>(loadChatDefaults());
  let seenPanes = new Map<string, Set<string>>();
  const restoring = new Set<string>();
  const applyDefaults = (pane: string, tries = 20) => {
    const params = defaultsParams(chatDefaults());
    if (!params) return;
    // Not taken yet: its session is still starting. When nobody knows whether it was taken it is not sent again.
    api.command(pane, "set", params).catch((e) => { if (tries > 1 && !(e instanceof NotConfirmed)) setTimeout(() => applyDefaults(pane, tries - 1), 1500); });
  };
  // A run coming back from its report keeps its own model and mode (the server restores them).
  const newChats = (panes: string[]) => panes.filter((pane) => !restoring.has(serverOf(pane))).forEach((pane) => applyDefaults(pane));
  onCleanup(nodes.onOpened(newChats));
  // A deck-server too old to say which panes were opened: what its tree shows for the first time.
  createEffect(() => {
    const panes = (fullTree()?.panes ?? []).filter((x) => nodes.statusOf(serverOf(x.pane_id))?.state === "older").map((x) => ({ pane: x.pane_id, server: serverOf(x.pane_id) }));
    if (!fullTree()) return;
    const { fresh, seen } = newPanes(seenPanes, panes);
    seenPanes = seen;
    newChats(fresh);
  });

  // ---- servers (docs/architecture.md) ----------------------------------------
  // Connection lives in PREFERENCES; the deck tab's menu only filters what is shown.
  const [servers, { refetch: refetchServers, mutate: setServers }] = createResource<ServersView | undefined>(async (_, { value }) => {
    try { return await api.servers(); } catch (e) {
      // A backend without SERVERS (an older Rust side under `tauri dev` with a
      // newer webview): one unnamed server, i.e. the single-server Deck.
      return value ?? (/servers_list/.test(String(e)) ? LEGACY_SERVERS : undefined);
    }
  });
  const connected = () => connectedServers(servers());
  const offered = () => offeredServers(servers());
  /** Why the last tree fetch or event stream failed, for the servers that have to be asked. */
  const [down, setDown] = createSignal<Record<string, string>>({});
  const [scope, setScopeRaw] = createSignal<Scope>(remembered("deck.scope") ?? "all");
  const setScope = (s: Scope) => { setScopeRaw(s); remember("deck.scope", s === "all" ? null : s); };
  /** The chosen scope while that server is connected, else ALL (the choice itself is kept). */
  const shown = (): Scope => { const s = scope(); return s !== "all" && connected().some((x) => x.id === s) ? s : "all"; };
  /** Why a connected server cannot be reached, or null. A node's own state decides; without one its polls and its list entry do. */
  const errorOf = (id: string): string | null => {
    const node = nodes.statusOf(id), s = connected().find((x) => x.id === id);
    if (node?.state === "live") return null;
    if (node?.state === "offline") return node.error ?? s?.status.error ?? "offline";
    return down()[id] ?? (s?.status.state === "offline" ? s.status.error ?? "offline" : null);
  };
  const isDown = (id: string) => errorOf(id) !== null;
  /** What the one bar at the bottom says: nothing at all is reachable. */
  const offline = () => { const all = connected(); return all.length && all.every((s) => isDown(s.id)) ? errorOf(all[0].id) : null; };
  // Both connections to each machine; without the second one everything goes through the first, slower.
  const [lanes, setLanes] = createSignal<LaneInfo[]>([]);
  const readLanes = () => { if (connected().some((s) => s.remote)) api.lanes().then(setLanes, () => {}); };
  /** How far what is shown of a node can be trusted: a small mark beside its name, and in words. */
  const nodeMark = (id: string): NodeNote | null => {
    const s = connected().find((x) => x.id === id), status = nodes.statusOf(id);
    const fault = s?.remote ? laneFault(lanes(), s.machine) : null;
    const kind = markOfNode(status, s?.kind, !!fault);
    if (!kind) return null;
    const at = status?.as_of_ms ? new Date(status.as_of_ms).toLocaleString([], { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit" }) : null;
    const missing = (status?.missing ?? []).map((k) => wording.nodeState.parts[k as keyof typeof wording.nodeState.parts] ?? k);
    return { kind, text: wording.nodeState.mark[kind], title: kind === "old" ? wording.nodeState.old(at) : kind === "older" ? wording.nodeState.older(missing.join(", ")) : kind === "lane" ? wording.nodeState.lane(fault ?? "") : wording.nodeState.syncing };
  };
  /** Where a new space goes when nothing else says: the shown server, else the first online one. */
  const targetServer = () => { const s = shown(); if (s !== "all") return s; return (connected().find((x) => !isDown(x.id)) ?? connected()[0])?.id ?? null; };
  const [srvMenu, setSrvMenu] = createSignal(false);
  const [prefsOpen, setPrefsOpen] = createSignal(false);
  const [scanning, setScanning] = createSignal(false);
  const [prefsError, setPrefsError] = createSignal<string | null>(null);
  const serverCall = (work: Promise<ServersView>) =>
    work.then((v) => { setServers(v); setPrefsError(null); }).catch((e) => setPrefsError(String(e)));
  const scanServers = () => { setScanning(true); serverCall(api.serversScan()).finally(() => setScanning(false)); };
  const openPrefs = () => { setSrvMenu(false); setMenu(null); setOverlay(null); setPrefsOpen(true); scanServers(); };
  // Found servers stop being "new" (the gear's cyan dot) once the list was seen.
  const closePrefs = () => { setPrefsOpen(false); serverCall(api.serversSeen()); };
  const connectServer = (id: string) => serverCall(api.serverConnect(id));
  // Each of these is of one server, as the accounts are (accounts.ts).
  const [accountsError, setAccountsError] = createSignal<{ server: string | null; message: string } | null>(null);
  // The switch in flight (null = idle) and the last switch failure.
  const [switching, setSwitching] = createSignal<{ server: string | null; number: number } | null>(null);
  const [switchError, setSwitchError] = createSignal<(SwitchError & { server: string | null }) | null>(null);

  // Fetchers never reject: a Solid resource in the errored state throws on read,
  // which would take the whole render down. Errors go to signals; the previous
  // value is kept so the UI stays populated while a server is unreachable.
  // Only the latest fetch of each resource may touch the status signals: a
  // slow, stale `herdr_tree` finishing after a fresh one must not flip OFFLINE.
  const gate = createLatestGate();
  // Every connected server's tree, joined (ids `<server>|<id>`). A deck-server's comes by itself
  // with its state (nodeStore.ts), at first as Deck last saw it; the others are asked: at each
  // of their events and every 15 s. One that fails keeps its last known part, shown dimmed.
  const connectedKey = createMemo(() => (servers() ? JSON.stringify(connected().map((s) => s.id)) : null));
  createEffect(on(connectedKey, (key) => { if (key !== null) nodes.keep(JSON.parse(key) as string[]); }));
  onMount(() => { void nodes.start(); });
  const [asked, setAsked] = createSignal<Readonly<Record<string, Tree>>>({});
  const toAsk = createMemo<string[]>(() => (nodes.known() === null ? [] : connected().map((s) => s.id).filter((id) => nodes.known() === false || polled(nodes.statusOf(id)))), [], { equals: (a, b) => a.length === b.length && a.every((x, i) => x === b[i]) });
  // (Of these, too, a status changes in its tree, which stays.)
  const askedKeeps = new Map<string, LiveKeep>();
  const keepOf = (id: string) => askedKeeps.get(id) ?? askedKeeps.set(id, createLiveKeep()).get(id)!;
  const refetchTree = async () => {
    const ids = toAsk();
    if (!ids.length) return;
    const seq = gate.begin("tree");
    const r = await api.tree(ids);
    if (!gate.isCurrent("tree", seq)) return;
    batch(() => {
      setDown((d) => ({ ...Object.fromEntries(Object.entries(d).filter(([id]) => !ids.includes(id))), ...r.down }));
      setAsked((t) => ({ ...t, ...Object.fromEntries(Object.entries(r.trees).map(([id, x]) => [id, keepOf(id).whole(x)])) }));
    });
  };
  createEffect(on(toAsk, () => { void refetchTree(); }));
  const treeOfServer = (id: string): Tree | undefined => nodes.treeOf(id) ?? asked()[id];
  // The joined trees, their indexes and who started whom (deckTree.ts): built again only when something moved, came or went.
  const { fullTree, tree, fullIndex, treeIndex, owners, crew } = createDeckTree({
    servers: () => (servers() ? connected().map((s) => s.id) : undefined), treeOf: treeOfServer,
    scope: () => { const s = shown(); return s === "all" ? null : s; },
  });
  const panesOf = (id: string) => treeOfServer(id)?.panes.length ?? 0;
  // A server nothing changed on keeps its section: only the others are built again.
  const sections = createMemo((was: SidebarSection[]): SidebarSection[] =>
    shown() === "all" && connected().length > 1
      ? connected().map((s) => {
          const now: SidebarSection = { id: s.id, name: s.name, error: errorOf(s.id), connecting: s.status.state === "connecting", mark: nodeMark(s.id), tree: treeOfServer(s.id) };
          const old = was.find((x) => x.id === s.id);
          return old && old.name === now.name && old.error === now.error && old.connecting === now.connecting && old.tree === now.tree && old.mark?.title === now.mark?.title ? old : now;
        })
      : [], []);
  // A pane remembered by a single-server Deck (no server in its id) is the primary server's.
  createEffect(() => {
    const first = connected()[0]?.id;
    const sel = selectedPane();
    if (first && sel && !sel.includes("|")) setSelectedPane(migrateKey(sel, first));
  });
  // The session on screen (nav.ts): only the user changes it, unless it is closed.
  let trail: string[] = [];
  const currentPane = createMemo<string | null>((was) => {
    // At the start: the session picked last is on a server that has not said anything yet.
    const at = selectedPane() && serverOf(selectedPane()!);
    if (was === null && at && connected().some((s) => s.id === at) && !treeOfServer(at) && !isDown(at)) return null;
    return shownPane(tree(), selectedPane(), was, trail);
  }, null);
  const selectPane = (id: string) => { setSelectedPane(id); api.focus("pane", id).catch(() => {}); };
  // BACK: whatever changed the session, the one before it is a click away.
  const [previous, setPrevious] = createSignal<string | null>(null);
  let goingBack = false;
  let lastShown: string | null = null; // kept over a moment without any session (every link down)
  createEffect(on([currentPane, tree], ([now, t], was) => {
    const from = was?.[0] ?? null;
    if (now && now !== from) { trail = visit(trail, goingBack ? null : from ?? lastShown, now); lastShown = now; }
    goingBack = false;
    setPrevious(backTo(trail, t?.panes ?? [], now));
  }));
  const goBack = () => { const id = previous(); if (id) { goingBack = true; selectPane(id); } };
  // Bookmarks: this Deck's own, over every server.
  const markStore = typeof localStorage === "undefined" ? undefined : localStorage;
  const [marks, setMarksRaw] = createSignal<Bookmark[]>(loadMarks(markStore));
  const setMarks = (list: Bookmark[]) => { if (list !== marks()) { setMarksRaw(list); saveMarks(markStore, list); } };
  const toggleBookmark = (id: string) => setMarks(toggleMark(marks(), id, fullIndex()));
  /** The tree of this server is what is there now: a session that is not in it is closed. */
  const sureOf = (id: string) => connected().some((s) => s.id === id) && !!treeOfServer(id) && !isDown(id) && !["stale", "syncing", "offline"].includes(nodes.statusOf(id)?.state ?? "");
  const sureServers = createMemo(() => connected().map((s) => s.id).filter(sureOf).join("\n"));
  createEffect(on([fullTree, sureServers], ([t]) => { if (t) setMarks(follow(marks(), fullIndex(), sureOf)); }));
  /** With one server chosen, only its own. */
  const shownMarks = createMemo(() => { const s = shown(); return s === "all" ? marks() : marks().filter((b) => serverOf(b.pane) === s); });
  const markItems = (id: string | undefined) => (id ? [{ get label() { return isMarked(marks(), id) ? wording.nav.unmark : wording.nav.mark; }, get hint() { return isMarked(marks(), id) ? "" : wording.nav.markHint; }, run: () => toggleBookmark(id) }] : []);
  /** What the sessions started by `pane` wait on: shown and answered in its chat. */
  const crewAsks = (pane: string) => crew(pane)
    .map((w) => { const a = agentOf(w.id); return { paneId: w.id, name: w.row, asks: a?.asks ?? [], away: a?.connected === false }; })
    .filter((w) => w.asks.length > 0);

  // ---- ACCOUNTS: the Claude accounts of the machine that owns the selected
  // session (deck-server keeps them; a stock Herdr has none) -----------------
  const kindOf = serverKind;
  /** A new pane on this server runs Claude headless by itself (docs/adr/0003-headless-claude.md). */
  const onDeckServer = (id: string | null) => kindOf(id) === "deck-server";
  /** The server ACCOUNTS and the badge show: the selected session's, else where a new space would go. */
  const accountsServer = createMemo((): string | null => { const p = currentPane(); return p !== null ? serverOf(p) : targetServer(); });
  const nodeName = (id: string | null) => connected().find((s) => s.id === id)?.name ?? id ?? "";
  const accountsServerName = () => nodeName(accountsServer());
  /** `x` while the server it is of is the one shown. */
  const ofShown = <T extends { server: string | null }>(x: T | null) => (x && sameServer(x.server, accountsServer()) ? x : null);
  /** The pane's machine has no login (its accounts say so), or Claude refused the one it has. */
  const signInNeeded = (paneId: string) => {
    const l = accounts();
    const noLogin = !!l && l.managed !== false && l.signedIn === false && serverOf(paneId) === accountsServer();
    if (noLogin) return true;
    const a = agentOf(paneId);
    // Claude's refusal from before a finished sign-in is dealt with: only another one brings the card back.
    return !!a?.auth && a.auth !== signedIn().get(paneId);
  };
  /** The refusal (`auth`) per pane that a finished sign-in in its chat dealt with. */
  const [signedIn, setSignedIn] = createSignal(new Map<string, string>());
  const markSignedIn = (paneId: string) => { const auth = agentOf(paneId)?.auth; if (auth) setSignedIn((m) => new Map(m).set(paneId, auth)); };
  const accountsKey = () => (servers() ? JSON.stringify([accountsServer(), onDeckServer(accountsServer())]) : false);
  const [accountsRead, { refetch: refetchAccounts, mutate: setAccountsRead }] = createResource<KeptAccounts | undefined, string | false>(accountsKey, async (key, { value }) => {
    const [server, managed] = JSON.parse(String(key)) as [string | null, boolean];
    const seq = gate.begin("accounts");
    if (!managed) { setAccountsError(null); return { server, list: UNMANAGED }; }
    try {
      const l = await api.accountsList(server);
      if (!gate.isCurrent("accounts", seq)) return value;
      setAccountsError(null);
      setSwitchError(null);
      return { server, list: l };
    } catch (e) {
      if (!gate.isCurrent("accounts", seq)) return value;
      setAccountsError({ server, message: String(e) });
      return afterFailure(value, server);
    }
  });
  /** The accounts of the server shown; none while it was not read yet. */
  const accounts = () => accountsOf(accountsRead(), accountsServer());
  /** What `server` answered to a switch, a removal or a sign-in; dropped when another one is shown by then. */
  const takeAccounts = (server: string | null, list: AccountList) => setAccountsRead((kept) => answered(kept, accountsServer(), server, list));

  /** `server` is the one whose list `n` is from: a menu may outlive the session it was opened in. */
  const switchAccount = (server: string | null, n: number) => {
    if (switching() !== null || accountsOf(accountsRead(), server)?.managed === false) return; // one switch at a time
    setSwitching({ server, number: n });
    setSwitchError(null);
    api.accountsSwitch(server, n)
      .then((l) => { takeAccounts(server, l); nodes.clearServerErrors(server ?? ""); })
      .catch((e) => setSwitchError({ server, number: n, message: String(e) }))
      .finally(() => { setSwitching(null); refetchAccounts(); });
  };
  // AUTO-SWITCH runs on each deck-server (ADR 0007). Every 30 s Deck asks
  // each connected one for its accounts: a new `switched` decision becomes
  // a notification; a server never configured gets Deck's older local
  // settings once. A deck-server too old to switch by itself is switched by
  // Deck, with the local settings, as before (at most once in 2 minutes).
  const seenSwitch = new Map<string, number>();
  const localSwitchedAt = new Map<string, number>();
  const switchLocally = async (srv: { id: string; name: string }, l: AccountList) => {
    if (switching() !== null || Date.now() - (localSwitchedAt.get(srv.id) ?? 0) < 120_000) return;
    const n = nextAccount(l.accounts, localAutoSwitch());
    if (n === null) return;
    localSwitchedAt.set(srv.id, Date.now());
    const from = l.accounts.find((a) => a.active), to = l.accounts.find((a) => a.number === n)!;
    const next = await api.accountsSwitch(srv.id, n);
    takeAccounts(srv.id, next);
    nodes.clearServerErrors(srv.id);
    api.notify(lexicon.messages.identity.switched, wording.alerts.quotaSwitched(srv.name, from ? accountLabel(from) : "—", accountLabel(to))).catch(() => {});
  };
  const watchSwitches = async () => {
    for (const srv of connected()) {
      if (!onDeckServer(srv.id) || isDown(srv.id)) continue;
      try {
        const l = await api.accountsList(srv.id);
        const nameOf = (email: string) => { const a = l.accounts.find((x) => x.email.toLowerCase() === email.toLowerCase()); return a ? accountLabel(a) : email; };
        const seen = seenSwitch.get(srv.id);
        const text = seen === undefined ? null : switchNotice(srv.name, l.switched, seen, nameOf);
        seenSwitch.set(srv.id, l.switched?.at_ms ?? 0);
        if (text) {
          api.notify(l.switched?.to ? lexicon.messages.identity.switched : lexicon.messages.quota.depleted, text).catch(() => {});
          takeAccounts(srv.id, l);
          nodes.clearServerErrors(srv.id);
        }
        if (l.managed === false) continue;
        const settings = await settingsOf(api.autoSwitchGet(srv.id));
        if (!settings) { await switchLocally(srv, l); continue; }
        const send = migrationFor(srv.id, settings);
        if (send) { await api.autoSwitchSet(srv.id, send); refetchPages(); }
        if (settings.configured === false) markMigrated(srv.id);
      } catch { /* the server is away or older, or cannot read its settings; the next round tries again */ }
    }
  };
  // Preferences → ACCOUNTS: every connected server, with its accounts and
  // the AUTO-SWITCH settings of whoever keeps them (the server, or Deck for
  // an older deck-server).
  const [accountPages, { refetch: refetchPages, mutate: setPages }] = createResource<AccountPage[], string | false>(
    () => (prefsOpen() ? connected().map((x) => x.id).join("|") : false),
    () => Promise.all(connected().map(async (srv): Promise<AccountPage> => {
      const deck = onDeckServer(srv.id);
      const l = deck && !isDown(srv.id) ? await api.accountsList(srv.id).catch(() => null) : null;
      const said = l && l.managed !== false ? await settingsOf(api.autoSwitchGet(srv.id)).catch((e) => ({ unread: plain(e) })) : null;
      const unread = said && "unread" in said ? said.unread : undefined;
      const server = said && !("unread" in said) ? said : null;
      const mode = unread === undefined ? accountsMode(!!l, l?.managed !== false, server) : "server";
      return { unread, id: srv.id, name: srv.name, mode, reachable: !deck || !!l, accounts: l?.accounts ?? [], settings: server ?? localAutoSwitch() };
    })));
  const saveAutoSwitch = (id: string, next: AutoSwitch) => {
    const page = accountPages()?.find((x) => x.id === id);
    if (!page) return;
    if (page.mode === "local") {
      setLocalAutoSwitch(next);
      setPages((ps) => ps?.map((x) => (x.mode === "local" ? { ...x, settings: next } : x)));
      return;
    }
    setPages((ps) => ps?.map((x) => (x.id === id ? { ...x, settings: next } : x)));
    api.autoSwitchSet(id, next)
      .then((s) => setPages((ps) => ps?.map((x) => (x.id === id ? { ...x, settings: s } : x))))
      .catch((e) => { showError(wording.errors.autoSwitch(e)); refetchPages(); });
  };
  const removeAccount = (server: string | null, a: Account) =>
    api.accountsRemove(server, a.number).then((l) => takeAccounts(server, l)).catch((e) => showError(wording.errors.removeIdentity(e)));
  /** "+ ADD ACCOUNT": the sign-in card for the accounts' server. */
  const [addAccountFor, setAddAccountFor] = createSignal<string | null | undefined>(undefined);
  /** The account the sign-in dialog signs in again (null: a new one). */
  const [reloginEmail, setReloginEmail] = createSignal<string | null>(null);

  // ---- M3: tree actions, context menus, palette, hotkeys -------------------
  // Action failures (Herdr refused, link down) show in the title bar for a while.
  const [actionError, setActionError] = createSignal<string | null>(null);
  let errorTimer: number | undefined;
  const showError = (m: string) => {
    setActionError(nativeError(m));
    clearTimeout(errorTimer);
    errorTimer = window.setTimeout(() => setActionError(null), 8000);
  };
  // M5: the signed release of the chosen channel (updates.ts), offered in DECK
  // CONFIG › UPDATES; nothing installs by itself. A dev build shows it but installs nothing.
  const devBuild = inTauri && import.meta.env.DEV;
  const [channel, setChannelRaw] = createSignal<Channel>(loadChannel());
  const [deckUpdate, setDeckUpdate] = createSignal<DeckUpdate>({ offer: null, checked: false, installing: false, error: null });
  const checkUpdate = () => {
    const asked = channel();
    const set = (x: Partial<DeckUpdate>) => { if (channel() === asked) setDeckUpdate((s) => ({ ...s, ...x })); };
    return api.updateCheck(asked === "preview")
      .then((offer) => set({ offer, checked: true, error: null }))
      .catch((e) => { console.info("[update] check failed:", String(e)); set({ error: String(e) }); });
  };
  const installUpdate = () => {
    const { offer, installing } = deckUpdate();
    if (installing || !offer) return;
    setDeckUpdate((s) => ({ ...s, installing: true }));
    api.updateInstall(offer.version).catch((e) => { setDeckUpdate((s) => ({ ...s, installing: false })); showError(wording.updates.failed(e)); });
  };
  const runAction = (action: TreeAction, id?: string | null, options?: ActionOptions) =>
    api.action(action, id, options)
      .then(() => { refetchTree(); if (action.endsWith(".close")) refetchArchive(); })
      .catch((e) => {
        const m = String(e);
        // A primary worktree workspace needs explicit group intent; ask once more with it.
        if (action === "workspace.close" && m.includes("workspace_group_close_required") && !options?.close_group) {
          showError(wording.errors.groupHasWorktrees);
          return;
        }
        showError(`${action}: ${m}`);
      });

  // ---- ARCHIVE (cold storage): closed spaces that can be restored ----------
  // HARNESS, UPLINK, ARCHIVE and QUICKHACKS follow the deck tab's scope: the
  // data of each server comes from its own machine (sources.ts).
  type View = "deck" | "harness" | "archive" | "uplink" | "telemetry";
  const [view, setViewRaw] = createSignal<View>((["harness", "archive", "uplink", "telemetry"] as const).find((v) => v === remembered("deck.view")) ?? "deck");
  const setView = (v: View) => { setViewRaw(v); remember("deck.view", v); };
  /** The servers HARNESS / UPLINK / ARCHIVE / QUICKHACKS show. */
  const viewServers = createMemo(() => shownServers(connected(), shown()));
  type PerServer<T> = Record<string, { data?: T; error?: string | null }>;
  /** Fetch `get` for every server in `ids` at once; a failed one keeps its last data with the error. */
  const perServer = async <T,>(ids: string[], prev: PerServer<T> | undefined, get: (id: string) => Promise<T>): Promise<PerServer<T>> => {
    const out: PerServer<T> = {};
    await Promise.all(ids.map(async (id) => {
      try { out[id] = { data: await get(id) }; } catch (e) { out[id] = { data: prev?.[id]?.data, error: sourceError(e) }; }
    }));
    return out;
  };
  const connectedIds = () => (servers() ? JSON.stringify(connected().map((s) => s.id)) : false);
  const [archives, { refetch: refetchArchive }] = createResource<PerServer<ArchiveEntry[]>, string | false>(connectedIds, (key, { value }) =>
    perServer(JSON.parse(key as string) as string[], value, (id) => api.archiveList(id)));
  const archiveSources = createMemo(() => sourcesOf(viewServers(), archives() ?? {}));
  const archiveClosed = () => archiveSources().reduce((n, s) => n + (s.data ?? []).filter((e) => e.status === "closed").length, 0);
  const [archiveBusy, setArchiveBusy] = createSignal<string | null>(null);
  const [archiveError, setArchiveError] = createSignal<string | null>(null);
  const archiveRun = (key: string, work: Promise<unknown>, after?: () => void) => {
    setArchiveBusy(key);
    setArchiveError(null);
    work.then(() => { after?.(); }).catch((e) => setArchiveError(String(e))).finally(() => { setArchiveBusy(null); refetchArchive(); });
  };
  const archiveClose = (w: Workspace, closeGroup = false) =>
    api.archiveClose(w.workspace_id, closeGroup)
      .then(() => { refetchTree(); refetchArchive(); })
      .catch((e) => {
        const m = String(e);
        if (m.includes("workspace_group_close_required") && !closeGroup) {
          showError(wording.errors.archiveHasWorktrees);
          return;
        }
        showError(wording.errors.archive(m));
      });
  // An entry comes back on the server whose archive it is in.
  const archiveRestore = (server: string, id: string) =>
    archiveRun(`${server}|${id}`, api.archiveRestore(id, server).then((r) => { setView("deck"); refetchTree(); return r; }));
  // Several sessions (a worktree or a whole repo) go one after another; the
  // table refreshes once at the end. The first failure stops the rest.
  const archiveDeleteMany = (server: string, plan: { id: string; removeWorktree: boolean }[]) => {
    if (!plan.length) return;
    archiveRun(`${server}|${plan[0].id}`, (async () => { for (const step of plan) await api.archiveDelete(step.id, server, step.removeWorktree); })());
  };
  const archiveSummarize = (server: string, id: string) => archiveRun(`${server}|${id}`, api.archiveSummarize(id, server));
  const [groups, { refetch: refetchGroups, mutate: setGroups }] = createResource<RepoGroup[]>(async () => {
    try { return await api.archiveGroupsGet(); } catch { return []; }
  }, { initialValue: [] });
  const saveGroups = (next: RepoGroup[]) => {
    setGroups(next);
    api.archiveGroupsSet(next).then((saved) => setGroups(saved)).catch((e) => { setArchiveError(String(e)); refetchGroups(); });
  };
  // HARNESS: Claude Code config of each server's archive repositories (+ its
  // ~/.claude), read on that server's machine; rescanned when a repo set changes.
  const harnessRefs = createMemo(() => {
    if (!servers()) return false as const;
    const a = archives();
    return JSON.stringify(connected().map((s) => [s.id, harnessRepos(a?.[s.id]?.data ?? [])]));
  });
  const [harnesses, { refetch: refetchHarness }] = createResource<PerServer<HarnessRepo[]>, string | false>(harnessRefs, async (key, { value }) => {
    const refs = new Map(JSON.parse(key as string) as [string, { key: string; name: string; root: string }[]][]);
    return perServer([...refs.keys()], value, (id) => api.harnessScan(id, refs.get(id) ?? []));
  });
  const harnessSources = createMemo(() => sourcesOf(viewServers(), harnesses() ?? {}));
  /** HARNESS › SYNC: one reachable server per machine (its deck-server when it has one), whatever the deck tab shows. */
  const syncMachines = createMemo(() => {
    const per = new Map<string, ReturnType<typeof connected>[number]>();
    for (const s of connected()) {
      if (isDown(s.id)) continue;
      const have = per.get(machineOf(s));
      if (!have || (have.kind !== "deck-server" && s.kind === "deck-server")) per.set(machineOf(s), s);
    }
    const list = [...per.values()].map((s) => ({ id: s.id, name: s.name, remote: !!s.remote }));
    // This computer is always there: Deck's own bridge reaches it without a server.
    if (!list.some((m) => !m.remote)) list.unshift({ id: "@here", name: "this PC", remote: false });
    return list;
  });
  /** The harness of one server's machine (chat's slash commands, QUICKHACKS, OPEN REPOSITORY). */
  const harnessOf = (server: string | null | undefined) => (server ? harnesses()?.[server]?.data : undefined);

  // QUICKHACKS: pinned harness launchers (Deck's quickhacks.json), each of the server it was pinned from.
  const [hacksSaved, { mutate: setHacksSaved }] = createResource(() => api.quickhacksGet().catch(() => ({ hacks: [], collapsed: false })));
  const saveHacks = (next: { hacks: Hack[]; collapsed: boolean }) => {
    setHacksSaved(next);
    api.quickhacksSet(next).then((saved) => setHacksSaved(saved)).catch((e) => showError(String(e)));
  };
  // The right side (#74): the strip, and the open panel beside the chat or, without room for both, over it.
  createEffect(on(hacksSaved, (saved) => { if (saved) adoptDock(saved.collapsed); }));
  const [windowWidth, setWindowWidth] = createSignal(window.innerWidth);
  onMount(() => { const f = () => setWindowWidth(window.innerWidth); window.addEventListener("resize", f); onCleanup(() => window.removeEventListener("resize", f)); });
  const dockOver = createMemo(() => dock().open !== null && liesOver(windowWidth(), sideWidth(), hacksWidthRaw(), daemonsWidth()));
  const dockColumn = () => STRIP + (dock().open && !dockOver() ? hacksWidthRaw() : 0);
  // A hack pinned before hacks had a server gets this computer's deck-server
  // once, written down, instead of a guess on every start.
  createEffect(() => {
    const saved = hacksSaved();
    const home = homeOf(connected());
    if (!saved || !home || !saved.hacks.some((h) => !h.server)) return;
    saveHacks({ ...saved, hacks: saved.hacks.map((h) => (h.server ? h : { ...h, server: home })) });
  });
  const [hacksView, setHacksViewRaw] = createSignal<HacksView>(hacksViewOf(remembered(HACKS_VIEW_KEY)));
  const setHacksView = (v: HacksView) => { setHacksViewRaw(v); remember(HACKS_VIEW_KEY, v); };
  /** CHANGE ICON: the slot whose icon is being picked. */
  const [iconFor, setIconFor] = createSignal<string | null>(null);
  const iconHack = () => hacksSaved()?.hacks.find((h) => h.id === iconFor()) ?? null;
  /** Saves the pinned list changed by `change`; the rest of what is saved stays. */
  const changeHacks = (change: (hacks: Hack[]) => Hack[]) => {
    const saved = hacksSaved();
    const next = saved && change(saved.hacks);
    if (saved && next && next !== saved.hacks) saveHacks({ ...saved, hacks: next });
  };
  /**
   * What can be done with a pinned hack besides launching it. COPY TO / MOVE TO: it lands on the
   * other server (its harness entry there, when it has one).
   */
  const hackMenu = (e: MouseEvent, h: Hack, shown: Hack[]) => {
    const from = h.server ?? homeOf(connected());
    const i = shown.findIndex((x) => x.id === h.id);
    const own: MenuItem[] = [
      { get label() { return wording.quickhacks.changeIcon; }, get hint() { return wording.quickhacks.changeIconHint; }, run: () => setIconFor(h.id) },
      { get label() { return wording.quickhacks.moveUp; }, disabled: i <= 0, run: () => changeHacks((all) => moveHack(all, h.id, -1, shown)) },
      { get label() { return wording.quickhacks.moveDown; }, disabled: i >= shown.length - 1, run: () => changeHacks((all) => moveHack(all, h.id, 1, shown)) },
      { get label() { return wording.quickhacks.copyPath; }, hint: h.path.split(/[\\/]/).slice(-2).join("/"), run: () => { api.clipboardWriteText(h.path).catch((er) => showError(String(er))); } },
    ];
    const last: MenuItem = { get label() { return lexicon.actions.quickhack.unslot; }, danger: true, run: () => changeHacks((all) => all.filter((x) => x.id !== h.id)) };
    const items = !from ? [] : transferItems(from, (mode, to) => {
      const saved = hacksSaved();
      if (!saved) return;
      const next = transferHack(saved.hacks, h.id, to.id, mode === "move", harnessOf(to.id));
      saveHacks({ ...saved, hacks: next });
      const there = hackItemIn(h, harnessOf(to.id));
      showError(wording.transfer.hackMoved(h.name, mode === "move", to.name, there === null));
    });
    setMenu({ x: e.clientX, y: e.clientY, title: `/${h.name}`, items: [...own, ...items, last] });
  };
  const hackSources = createMemo(() => viewServers().map((s) => ({
    id: s.id, name: s.name, kind: s.kind, remote: !!s.remote,
    data: { hacks: (hacksSaved()?.hacks ?? []).filter((h) => belongsTo(h, s, homeOf(connected()))), harness: harnessOf(s.id) },
    error: s.status.state === "offline" ? s.status.error ?? "offline" : null,
  })));

  // UPLINK: behind/ahead per open checkout (git on that server's machine,
  // after each tree and every minute), `git fetch` of each repo root every
  // 5 minutes, the pull log (each pull tagged with its server).
  const [gitSync, setGitSync] = createSignal<SyncTable>(new Map());
  /** Checkout paths of the open spaces per server (`roots`: main checkouts only). */
  const checkoutsByServer = (roots: boolean) => {
    const out = new Map<string, Set<string>>();
    for (const w of fullTree()?.workspaces ?? []) {
      const path = w.worktree?.checkout_path;
      if (!path || (roots && w.worktree?.is_linked_worktree)) continue;
      const id = serverOf(w.workspace_id);
      if (!out.has(id)) out.set(id, new Set());
      out.get(id)!.add(path);
    }
    return out;
  };
  let syncAt = 0;
  const refreshSync = async (force = false) => {
    if (!force && Date.now() - syncAt < 20_000) return;
    syncAt = Date.now();
    const parts = await Promise.all([...checkoutsByServer(false)].map(async ([id, paths]) =>
      [id, await api.uplinkSync(id, [...paths]).catch(() => null)] as const)); // git missing or busy: nothing new for that server
    setGitSync((was) => syncAfter(was, new Map(parts)));
  };
  // Pulls run in a terminal or by an agent never pass through Deck: each
  // server reads them from its checkouts' reflogs (an older server: none).
  const scanPulls = () => {
    const items = new Map<string, { repo: string; path: string }[]>();
    for (const w of fullTree()?.workspaces ?? []) {
      const path = w.worktree?.checkout_path;
      if (!path) continue;
      const id = serverOf(w.workspace_id);
      if (!items.has(id)) items.set(id, []);
      items.get(id)!.push({ repo: w.worktree?.repo_name ?? w.label, path });
    }
    return Promise.all([...items].map(([id, list]) => api.uplinkScan(id, list).catch(() => 0)));
  };
  const fetchRoots = () => Promise.all([...checkoutsByServer(true)].map(([id, roots]) => api.uplinkFetch(id, [...roots]).catch(() => ({})))).then(() => { void scanPulls(); return refreshSync(true); });
  createEffect(() => { if (fullTree()) void refreshSync(); });
  onMount(() => {
    const t1 = setInterval(() => void refreshSync(true), 60_000);
    const t2 = setInterval(() => void fetchRoots(), 5 * 60_000);
    setTimeout(() => void fetchRoots(), 8_000);
    onCleanup(() => { clearInterval(t1); clearInterval(t2); });
  });
  const [uplink, { refetch: refetchUplink, mutate: setUplink }] = createResource(() => api.uplinkList().then((r) => r.updates).catch(() => []));
  const [uplinkError, setUplinkError] = createSignal<string | null>(null);
  const uplinkSources = createMemo(() => viewServers().map((s) => ({
    id: s.id, name: s.name, kind: s.kind, remote: !!s.remote,
    data: (uplink() ?? []).filter((u) => belongsTo(u, s, homeOf(connected()))),
    error: null as string | null,
  })));
  const unseenUpdates = () => uplinkSources().reduce((n, s) => n + (s.data ?? []).filter((u) => !u.seen).length, 0);
  const pull = async (w: Workspace) => {
    const path = w.worktree?.checkout_path;
    if (!path) { showError("not a git checkout"); return; }
    const repo = w.worktree?.repo_name ?? w.label;
    showError(`pulling ${repo} · ${w.worktree?.branch ?? w.label}…`);
    try {
      const u = await api.uplinkPull(serverOf(w.workspace_id), repo, path);
      setUplinkError(null);
      refetchUplink();
      refreshSync(true);
      showError(u.commits.length ? wording.errors.pulled(u.commits.length, repo, u.branch) : `${repo} · ${u.branch}: already up to date`);
    } catch (e) { setUplinkError(String(e)); showError(`pull: ${String(e)}`); }
  };
  onMount(() => { let un: (() => void) | undefined; api.onUplink(() => refetchUplink()).then((u) => (un = u)); onCleanup(() => un?.()); });
  // Opening UPLINK marks everything seen; what was new then keeps its NEW mark until the tab is left.
  const [freshPulls, setFreshPulls] = createSignal<ReadonlySet<string>>(new Set());
  createEffect(() => {
    if (view() !== "uplink") { if (freshPulls().size) setFreshPulls(new Set<string>()); return; }
    if (!unseenUpdates()) return;
    const ids = uplinkSources().flatMap((s) => (s.data ?? []).filter((u) => !u.seen).map((u) => u.id));
    setFreshPulls((prev) => new Set([...prev, ...ids]));
    api.uplinkSeen().then((r) => setUplink(r.updates)).catch(() => {});
  });

  const [menu, setMenu] = createSignal<MenuState | null>(null);
  // "+ new tab" asks what to run: the tab is created, then the command is typed
  // into its shell once the prompt is up (as ARCHIVE's restore does).
  // The "+" picker: on a space it creates a tab, after OPEN REPOSITORY / NEW
  // WORKTREE it runs in the fresh space's own first pane (`pane`).
  const [newTabFor, setNewTabFor] = createSignal<{ workspaceId: string; pane?: string; main?: boolean } | null>(null);
  const newTab = (workspaceId: string, pane?: string, main?: boolean) => setNewTabFor({ workspaceId, pane, main });
  /** Stock Herdr: wait for the shell prompt (≤ 6 s), then type `command` + Enter into `paneId`. */
  const startIn = async (paneId: string, command: string) => {
    const t0 = Date.now();
    while (Date.now() - t0 < 6000) {
      await new Promise((res) => setTimeout(res, 300));
      try {
        const { read } = await api.paneRead(paneId, 8);
        const last = read.text.split("\n").map((l) => l.trimEnd()).filter(Boolean).pop() ?? "";
        if (/[>$%❯#]\s*$/.test(last)) break;
      } catch { /* not readable yet */ }
    }
    await api.sendText(paneId, command);
    await api.sendKeys(paneId, ["enter"]);
  };
  const createTab = createOnce();
  const openTab = async (target: { workspaceId: string; pane?: string; main?: boolean }, kind: TabKind | null) => {
    if (kind) remember("deck.newTabKind", kind.id === "custom" ? "claude" : kind.id);
    try {
      let paneId = target.pane;
      if (!paneId) {
        const r = (await createTab(target.workspaceId, () => api.action("tab.create", target.workspaceId).finally(() => { void refetchTree(); }))) as { root_pane?: { pane_id?: string } } | null | undefined;
        paneId = r?.root_pane?.pane_id;
      }
      if (!paneId) return;
      setSelectedPane(paneId);
      if (target.main) void assignMain(paneId);
      if (kind?.command) await startIn(paneId, kind.command);
    } catch (e) { showError(`tab.create: ${String(e)}`); }
  };
  // On deck-server every new pane is already a Claude chat: nothing to pick or type.
  const newTabOrPick = (workspaceId: string, pane?: string, main?: boolean) => {
    if (onDeckServer(serverOf(pane ?? workspaceId))) void openTab({ workspaceId, pane, main }, null);
    else newTab(workspaceId, pane, main);
  };
  // RUNS › ORCHESTRATORS (#51): + NEW MAIN picks a folder like OPEN REPOSITORY,
  // starts a chat there and asks its server to flag it MAIN. The server says
  // yes or no; a no keeps the chat and offers the flag again (no second chat).
  const [mainIntent, setMainIntent] = createSignal(false);
  const [mainRetry, setMainRetry] = createSignal<MainRetry | null>(null);
  const assignMain = async (paneId: string) => {
    setMainRetry(null);
    let last = "";
    // A new chat's agent links to its server a moment after the pane is there.
    for (let n = 0; n < 8; n++) {
      try { await api.agentCall(paneId, "main", { on: true }); refetchTree(); return; } catch (e) { last = String(e); }
      await sleep(1500);
    }
    const name = paneName(fullIndex(), paneId) || paneId;
    setMainRetry({ pane: paneId, name, error: last });
    showError(wording.sidebar.orchestra.mainFailed(name, last));
  };
  // CONSTRUCTS (#76): the bots of every linked node, whatever is picked or open here.
  const [moveAsked, setMoveAsked] = createSignal<{ name: string; from: string; to: string; answer: (yes: boolean) => void } | null>(null);
  const bots = createConstructs({
    servers: connected,
    chatName: (id) => (fullIndex().panes.has(id) ? paneName(fullIndex(), id) || id : null),
    // An agent wants a bot on another node: the user says yes or no, then it goes like a move of their own.
    askMove: async (id, from, to) => {
      const at = (n: string) => bots.nodes().find((x) => x.id === n);
      if (moveAsked()) throw new Error("another move waits for the user's answer");
      const yes = await new Promise<boolean>((answer) => setMoveAsked({ name: at(from)?.bots.find((b) => b.id === id)?.name ?? id, from: at(from)?.name ?? from, to: at(to)?.name ?? to, answer }));
      if (!yes) throw new Error("the user said no to the move");
      await bots.move(id, from, to);
    },
  });
  /** The bot whose card a link in a chat asked for; CONSTRUCTS opens it. */
  // Tasks that outlive a session (#142); their tab is there only while a node has the part.
  const work = createTasks({ servers: connected, ask: orch });
  createEffect(() => showTasksTab(work.nodes().length > 0));
  // From a task to the role or the skill it used, and back.
  const [askedTask, setAskedTask] = createSignal<string | null>(null);
  const [askedItem, setAskedItem] = createSignal<CatalogPick | null>(null);
  const [askedNode, setAskedNode] = createSignal<string | null>(null);
  const catalogNodes = createMemo(() => { const n = askedNode(), all = viewServers(); return [...all, ...connected().filter((s) => s.id === n && !all.some((x) => x.id === n))].filter((s) => s.kind === "deck-server").map((s) => ({ id: s.id, name: s.name })); });
  const showItem = (x: CatalogPick) => { setAskedNode(x.node); setAskedItem(x); setView("harness"); };
  const showTask = (node: string, id: string) => {
    if (!work.nodes().some((n) => n.id === node)) { showError(wording.work.notHere); return; }
    setView("deck"); setDock({ ...dock(), open: "tasks" }); setAskedTask(`${node}|${id}`);
  };
  const [askedBot, setAskedBot] = createSignal<string | null>(null);
  const showBot = (id: string) => {
    const pane = currentPane(), x = cardOf(id, placed(bots.nodes()), pane && serverOf(pane));
    if (!x) { showError(wording.constructs.strayed.gone(id)); return; }
    setView("deck");
    setDock({ ...dock(), open: "constructs" });
    setAskedBot(x.id);
  };
  const mainChats = createMemo((): MainChat[] => (fullTree()?.roles ?? []).filter((r) => r.main).map((r) => (
    { pane: r.pane_id, name: paneName(fullIndex(), r.pane_id) || r.pane_id, node: connected().find((s) => s.id === serverOf(r.pane_id))?.name ?? "" }
  )));
  const newMain = (server: string) => { setMainIntent(true); newRepo(server); };
  const newRunIn = (server: string) => { setMainIntent(false); newRepo(server); };
  // "+" next to SESSIONS: open a repository as a space, then ask what to run in it.
  const [repoBox, setRepoBox] = createSignal(false);
  /** The server the "+" was pressed for (a section header), else `targetServer()`. */
  const [repoServer, setRepoServer] = createSignal<string | null>(null);
  /** A server on another machine: its folders are not this computer's. */
  const isRemote = (id: string | null) => id !== null && !!servers()?.servers.find((s) => s.id === id)?.remote;
  /** Folders Claude Code knows on the remote machine the box is open for (null = still asking). */
  const [remoteFolders, setRemoteFolders] = createSignal<{ name: string; root: string }[] | null>(null);
  const newRepo = (server?: string) => {
    setRepoServer(server ?? null);
    setRemoteFolders(null);
    const target = server ?? targetServer();
    if (isRemote(target)) {
      if (onDeckServer(target)) api.reposList(target).then((r) => setRemoteFolders(r.folders)).catch(() => setRemoteFolders([]));
      else setRemoteFolders([]);
    }
    setRepoBox(true);
  };
  const repoTarget = () => repoServer() ?? targetServer();
  const repoServerName = () => { const id = repoTarget(); return connected().find((s) => s.id === id)?.name ?? ""; };
  const knownRepos = (): KnownRepo[] => {
    const norm = (p: string) => p.replace(/^\\\\\?\\/, "").replace(/[\\/]+/g, "/").replace(/\/$/, "").toLowerCase();
    const target = repoTarget();
    const open = new Set((fullTree()?.workspaces ?? []).filter((w) => target === null || serverOf(w.workspace_id) === target).map((w) => norm(w.worktree?.checkout_path ?? "")).filter(Boolean));
    // A server on another machine: the folders Claude Code knows there, never this computer's.
    if (isRemote(target)) return (remoteFolders() ?? []).map((f) => ({ name: f.name, root: f.root, open: open.has(norm(f.root)) }));
    return (harnessOf(target) ?? []).filter((r) => !r.personal && r.exists).map((r) => ({ name: r.name, root: r.root, open: open.has(norm(r.root)) }));
  };
  /** Opens `root` on the box's server; a failure is thrown for the box to show. */
  const openRepo = async (root: string) => {
    const server = repoTarget();
    if (server === null) throw new Error(wording.errors.noLinks);
    const r = await api.repoOpen(root, undefined, server);
    refetchTree();
    const main = mainIntent();
    setMainIntent(false);
    newTabOrPick(r.workspace_id, r.pane_id, main);
  };
  /** A typed path on the box's server (deck-server only; a stock Herdr cannot say). */
  const checkFolder = (path: string) => { const t = repoTarget(); return onDeckServer(t) ? api.folderState(t, path) : Promise.resolve(null); };
  const createFolder = (path: string) => api.folderCreate(repoTarget(), path);
  // "+" on a repository row: a new linked worktree, then ask what to run in it.
  const [wtBox, setWtBox] = createSignal<{ repo: string; root: string; server: string | null } | null>(null);
  const createWorktree = async (root: string, branch: string, base: string, server: string | null) => {
    try {
      const target = server ?? targetServer();
      if (target === null) { showError(wording.errors.noLinks); return; }
      const r = await api.worktreeCreate(root, branch, base || undefined, target);
      refetchTree();
      newTabOrPick(r.workspace_id, r.pane_id);
    } catch (e) { showError(`worktree.create: ${String(e)}`); }
  };
  // ---- COPY TO / MOVE TO another server (a repository, a branch, a session) ----
  type Xfer = { mode: "copy" | "move"; scope: "repo" | "branch" | "session"; repo: TRepo; branch?: TBranch; session?: string; from: { id: string; name: string }; to: { id: string; name: string } };
  const [xfer, setXfer] = createSignal<Xfer | null>(null);
  const [xferState, setXferState] = createSignal<TransferState | null>(null);
  const serverName = (id: string) => connected().find((s) => s.id === id)?.name ?? (id || wording.common.thisNode);
  /** The sidebar's repository node a space belongs to. */
  const repoNodeOf = (workspaceId: string): RepoNode | null =>
    buildTree(fullTree()).find((r): r is RepoNode => r.kind === "repo" && r.spaces.some((s) => s.id === workspaceId)) ?? null;
  /**
   * Every other connected server a transfer from `from` can go to — Herdr or
   * deck-server: the files are the work of Deck's bridge on each machine.
   * `otherMachine` keeps only servers on another machine (the harness).
   */
  const serverView = (id: string) => connected().find((s) => s.id === id);
  const transferTargets = (from: string, otherMachine = false) => {
    const src = serverView(from);
    return connected().filter((s) => s.id !== from && !isDown(s.id) && (!otherMachine || !src || machineOf(s) !== machineOf(src)));
  };
  const transferItems = (from: string, open: (mode: "copy" | "move", to: { id: string; name: string }) => void, otherMachine = false): MenuItem[] => {
    const src = serverView(from);
    const sub = (mode: "copy" | "move"): MenuItem[] => transferTargets(from, otherMachine).map((s) => ({
      label: s.name.toUpperCase(),
      hint: `${s.kind}${src && machineOf(s) === machineOf(src) ? " · this machine" : " · another machine"}`,
      run: () => open(mode, { id: s.id, name: s.name }),
    }));
    return [{ label: "COPY TO", hint: "keeps it here", items: sub("copy") }, { label: "MOVE TO", hint: "removes it here after", items: sub("move") }];
  };
  const xferRunning = () => { const st = xferState(); return !!st && !st.error && !st.done; };
  const openTransfer = (mode: "copy" | "move", scope: Xfer["scope"], workspaceId: string, to: { id: string; name: string }, paneId?: string) => {
    const node = repoNodeOf(workspaceId);
    if (!node) { showError("this space is not a git repository — nothing to transfer"); return; }
    const repo = repoOf(node, claudeSession);
    const branch = repo.branches.find((b) => b.workspaceId === workspaceId);
    if (scope === "session" && paneId && !branch?.sessions.find((x) => x.paneId === paneId)?.sessionId) {
      showError(wording.errors.noConversation);
      return;
    }
    if (xferRunning()) { showError(wording.transfer.running); return; }
    const from = serverOf(workspaceId);
    setXferState(null);
    setXfer({ mode, scope, repo, branch, session: paneId, from: { id: from, name: serverName(from) }, to });
  };
  const startTransfer = (plan: Plan, path: string) => {
    const x = xfer();
    if (!x) return;
    const move = x.mode === "move";
    // MOVE: what runs on the source closes once the target has it all. What does
    // not close stops the removal; what the user closed meanwhile is no error.
    const closeOnSource = async () => {
      const spaces = new Set(fullTree()?.workspaces.map((w) => w.workspace_id));
      const spaceOf = new Map(fullTree()?.panes.map((pn) => [pn.pane_id, pn.workspace_id]));
      const open = plan.worktrees.filter((w) => spaces.has(w.workspaceId));
      const root = open.find((w) => w.root);
      if (plan.whole && root) { await api.action("workspace.close", root.workspaceId, { close_group: true }); return; }
      const linked = open.filter((w) => !w.root);
      for (const w of linked) await api.action("workspace.close", w.workspaceId);
      // Sessions of the main checkout close one by one (the checkout stays).
      for (const s of plan.sessions) {
        const at = spaceOf.get(s.pane_id);
        if (at && !linked.some((w) => w.workspaceId === at)) await api.action("pane.close", s.pane_id);
      }
    };
    setXferState({ step: { phase: "Starting", percent: 0 } });
    const src = serverView(x.from.id), dst = serverView(x.to.id);
    // Same machine: nothing moves; the other server opens the same checkouts.
    const sameMachine = !!src && !!dst && machineOf(src) === machineOf(dst);
    const work: Promise<Pick<Transferred, "arrived" | "left">> = sameMachine
      ? (async () => {
          let left: string | undefined;
          if (move) {
            setXferState({ step: { phase: `Closing on ${x.from.name}`, percent: 50 } });
            await closeOnSource().catch((e) => { left = reasonOf(e); });
          }
          return { arrived: { path: plan.repo, ...inPlace(plan) }, left };
        })()
      : runTransfer({
          kind: "repo", from: x.from.id, to: x.to.id, fromName: x.from.name, toName: x.to.name, targetKind: dst?.kind,
          exportParams: exportParams(plan), path, move, removeParams: (arrived, packed) => removeParams(plan, arrived, packed), beforeRemove: closeOnSource,
          onStep: (step) => setXferState({ step }),
        });
    work.then(async ({ arrived, left }) => {
      const worktrees = (arrived.worktrees as { path: string; root: boolean }[] | undefined) ?? [];
      const sessions = (arrived.sessions as { id: string; cwd: string }[] | undefined) ?? [];
      await api.transferOpen(x.to.id, worktrees, sessions).catch((e) => showError(`opening on ${x.to.name}: ${String(e)}`));
      refetchTree();
      const text = wording.transfer.done({ move, name: plan.name, from: x.from.name, to: x.to.name, path: String(arrived.path ?? path), branches: worktrees.length, runs: sessions.length, left });
      setXferState({ step: { phase: wording.transfer.phase.complete, percent: 100 }, done: text, left: !!left });
      if (!xfer()) api.notify(wording.transfer.doneTitle, text).catch(() => {});
    }).catch((e) => {
      const m = reasonOf(e);
      setXferState((st) => ({ step: st?.step ?? { phase: "", percent: 0 }, error: m }));
      if (!xfer()) showError(`transfer: ${m}`);
    });
  };
  // ---- COPY TO / MOVE TO for the personal harness (~/.claude of a server's machine) ----
  type HarnessXfer = { mode: "copy" | "move"; items: HarnessPick[]; only?: string; from: { id: string; name: string }; to: { id: string; name: string } };
  const [hx, setHx] = createSignal<HarnessXfer | null>(null);
  const [hxState, setHxState] = createSignal<TransferState | null>(null);
  /** The personal harness of `server`'s machine, as HARNESS shows it; that machine's bridge packs it. */
  const personalPicks = (server: string): HarnessPick[] => {
    const r = harnessOf(server)?.find((x) => x.personal);
    if (!r) return [];
    return r.items.flatMap((i) => { const rel = harnessRel(i, r.root); return rel ? [{ rel, kind: i.kind, name: i.name }] : []; });
  };
  const harnessMenu = (server: string, e: MouseEvent, item?: HarnessItem) => {
    const r = harnessOf(server)?.find((x) => x.personal);
    const rel = item && r ? harnessRel(item, r.root) : null;
    const title = item ? item.name.toUpperCase() : wording.loadout.personalTitle;
    if (item && !rel) { setMenu({ x: e.clientX, y: e.clientY, title, items: [{ label: "STAYS ON THIS MACHINE", get hint() { return wording.loadout.staysHint; }, disabled: true }] }); return; }
    const src = connected().find((s) => s.id === server);
    const items: MenuItem[] = src
      ? transferItems(src.id, (mode, to) => {
          if (hxState() && !hxState()!.error && !hxState()!.done) { showError(wording.loadout.running); return; }
          setHxState(null);
          setHx({ mode, items: personalPicks(src.id), only: rel ?? undefined, from: { id: src.id, name: src.remote ? src.name : "this computer" }, to });
        }, true)
      : [{ label: "COPY TO · MOVE TO", get hint() { return wording.loadout.noLink; }, disabled: true }];
    if (item && rel && src) items.push({ label: "DELETE", hint: "from this machine", danger: true, items: [{ label: `YES, DELETE ${title}`, danger: true, run: () => deleteHarness(src.id, rel, item.name) }] });
    setMenu({ x: e.clientX, y: e.clientY, title, items });
  };
  /** DELETE in the catalogue: removes one personal item on `server`'s machine (the same removal a MOVE does). */
  const deleteHarness = (server: string, rel: string, name: string) => {
    api.machine<{ job: string }>(server, "deck.transfer.remove.start", { kind: "harness", items: [rel] })
      .then(({ job }) => waitJob(() => api.machine(server, "deck.transfer.status", { job })))
      .then((s) => { ended(s, "deleting"); refetchHarness(); })
      .catch((e) => showError(`delete ${name}: ${String(e).replace(/^Error: /, "")}`));
  };
  const startHarnessTransfer = (items: string[], onConflict: "overwrite" | "skip" | "keep_both") => {
    const x = hx();
    if (!x) return;
    const move = x.mode === "move";
    setHxState({ step: { phase: "Starting", percent: 0 } });
    runTransfer({
      kind: "harness", from: x.from.id, to: x.to.id, fromName: x.from.name, toName: x.to.name,
      exportParams: { kind: "harness", items }, onConflict, move, removeParams: harnessRemoval,
      onStep: (step) => setHxState({ step }),
    }).then((r) => {
      const text = harnessDone({ move, from: x.from.name, to: x.to.name, items }, r);
      setHxState({ step: { phase: wording.transfer.phase.complete, percent: 100 }, done: text, left: !!r.left });
      if (move) refetchHarness();
      if (!hx()) api.notify(wording.loadout.transferDone, text).catch(() => {});
    }).catch((e) => {
      const m = reasonOf(e);
      setHxState((st) => ({ step: st?.step ?? { phase: "", percent: 0 }, error: m }));
      if (!hx()) showError(wording.loadout.transferError(m));
    });
  };
  // RENAME for a space / tab / pane: Deck's prompt → `*.rename {label}`.
  const [ask, setAsk] = createSignal<{ title: string; value: string; ok: (v: string) => void } | null>(null);
  const rename = (kind: "workspace" | "tab" | "pane", id: string, current: string) =>
    setAsk({ title: `RENAME ${kind.toUpperCase()}`, value: current, ok: (label) => { if (label !== current) runAction(`${kind}.rename` as TreeAction, id, { label }); } });
  const [overlay, setOverlay] = createSignal<"palette" | "accounts" | null>(null);
  const overlayOpen = () => menu() !== null || overlay() !== null;
  const closeOverlays = () => { setMenu(null); setOverlay(null); };

  const workspaceMenu = (e: MouseEvent, w: Workspace) => setMenu({
    x: e.clientX, y: e.clientY, title: w.label.toUpperCase(),
    items: [
      { label: "FOCUS IN HERDR", hint: "workspace.focus", run: () => api.focus("workspace", w.workspace_id).catch((er) => showError(String(er))) },
      { label: "RENAME", hint: "workspace.rename", run: () => rename("workspace", w.workspace_id, w.label) },
      ...(w.worktree?.checkout_path ? [{ label: "PULL · UPDATE", get hint() { return wording.menu.pullHint; }, run: () => pull(w) }] : []),
      { label: "NEW TAB", hint: "tab.create", run: () => newTabOrPick(w.workspace_id) },
      { label: "NEW SPACE", hint: "workspace.create", run: () => runAction("workspace.create", w.workspace_id) },
      ...(w.worktree?.checkout_path ? transferItems(serverOf(w.workspace_id), (mode, to) => openTransfer(mode, "branch", w.workspace_id, to)) : []),
      { get label() { return wording.menu.closeArchive; }, get hint() { return wording.menu.keepForRestore; }, run: () => archiveClose(w) },
      { label: "CLOSE SPACE", hint: "workspace.close", danger: true, run: () => runAction("workspace.close", w.workspace_id) },
      // A primary repo workspace with linked worktrees refuses a plain close (workspace_group_close_required).
      ...(w.worktree ? [] : [
        { get label() { return wording.menu.closeArchiveWorktrees; }, get hint() { return `close_group, ${wording.menu.keepForRestore}`; }, run: () => archiveClose(w, true) },
        { label: "CLOSE SPACE + WORKTREES", hint: "close_group", danger: true, run: () => runAction("workspace.close", w.workspace_id, { close_group: true }) },
      ]),
    ],
  });
  // The pane a tab-level action applies to: its focused pane, else the first.
  const tabPane = (t: Tab) => { const ps = tree()?.panes.filter((p) => p.tab_id === t.tab_id) ?? []; return ps.find((p) => p.focused) ?? ps[0]; };
  // MAKE MAIN / UNSET MAIN: only for a chat whose server says it knows orchestrators
  // (it lists the chat's role); the server keeps the flag, the next tree shows it.
  const mainItems = (paneId: string | undefined) => {
    const role = paneId ? fullTree()?.roles?.find((r) => r.pane_id === paneId) : undefined;
    if (!paneId || !role) return [];
    return [{
      get label() { return role.main ? wording.menu.unsetMain : wording.menu.makeMain; },
      get hint() { return wording.menu.mainHint; },
      run: () => { api.agentCall(paneId, "main", { on: !role.main }).then(() => refetchTree()).catch((er) => showError(String(er))); },
    }];
  };
  const tabMenu = (e: MouseEvent, t: Tab) => setMenu({
    x: e.clientX, y: e.clientY, title: t.label.toUpperCase(),
    items: [
      { label: "FOCUS IN HERDR", hint: "tab.focus", run: () => api.focus("tab", t.tab_id).catch((er) => showError(String(er))) },
      { label: "RENAME", hint: "tab.rename", run: () => rename("tab", t.tab_id, t.label) },
      ...markItems(tabPane(t)?.pane_id),
      ...mainItems(tabPane(t)?.pane_id),
      { label: "NEW TAB", hint: "tab.create", run: () => newTabOrPick(t.workspace_id) },
      { label: "SPLIT RIGHT", hint: "pane.split", run: () => runAction("pane.split", tabPane(t)?.pane_id, { direction: "right" }) },
      { label: "SPLIT DOWN", hint: "pane.split", run: () => runAction("pane.split", tabPane(t)?.pane_id, { direction: "down" }) },
      { label: "CLOSE TAB", hint: "tab.close", danger: true, run: () => runAction("tab.close", t.tab_id) },
    ],
  });
  const paneMenu = (e: MouseEvent, pane: Pane) => setMenu({
    x: e.clientX, y: e.clientY, title: (pane.label || pane.display_agent || pane.agent || pane.title || pane.pane_id).toUpperCase(),
    items: [
      { label: "OPEN", run: () => selectPane(pane.pane_id) },
      { label: "FOCUS IN HERDR", hint: "pane.focus", run: () => api.focus("pane", pane.pane_id).catch((er) => showError(String(er))) },
      { label: "RENAME", hint: "pane.rename", run: () => rename("pane", pane.pane_id, pane.label ?? "") },
      ...markItems(pane.pane_id),
      ...mainItems(pane.pane_id),
      ...(claudeSession(pane.pane_id) ? transferItems(serverOf(pane.pane_id), (mode, to) => openTransfer(mode, "session", pane.workspace_id, to, pane.pane_id)) : []),
      { label: "SPLIT RIGHT", hint: "pane.split", run: () => runAction("pane.split", pane.pane_id, { direction: "right" }) },
      { label: "SPLIT DOWN", hint: "pane.split", run: () => runAction("pane.split", pane.pane_id, { direction: "down" }) },
      { label: "CLOSE PANE", hint: "pane.close", danger: true, run: () => runAction("pane.close", pane.pane_id) },
    ],
  });
  const repoMenu = (e: MouseEvent, r: RepoNode) => {
    const ws = (r.spaces.find((x) => x.root) ?? r.spaces[0])?.workspace;
    if (!ws) return;
    setMenu({ x: e.clientX, y: e.clientY, title: r.label.toUpperCase(), items: transferItems(serverOf(ws.workspace_id), (mode, to) => openTransfer(mode, "repo", ws.workspace_id, to)) });
  };
  const accountMenu = (e: MouseEvent, a: Account) => { const server = accountsServer(); setMenu({
    x: e.clientX, y: e.clientY, title: accountLabel(a).toUpperCase(),
    items: [
      // Getters: an open menu follows a lexicon switch.
      { get label() { return a.active ? lexicon.states.active : lexicon.actions.identity.switch; }, get hint() { return wording.menu.thisMachine(nodeName(server)); }, disabled: a.active || switching() !== null, run: () => switchAccount(server, a.number) },
      { get label() { return lexicon.actions.identity.rename; }, get hint() { return wording.menu.renameIdentityHint; }, run: () => setRenamingAccount(a.email) },
      { get label() { return lexicon.actions.identity.add; }, get hint() { return wording.menu.addIdentityHint; }, run: () => setAddAccountFor(server) },
      { get label() { return lexicon.actions.identities.refresh; }, get hint() { return wording.menu.refreshIdentitiesHint; }, run: () => refetchAccounts() },
      { get label() { return lexicon.actions.identity.remove; }, get hint() { return wording.menu.removeIdentityHint(a.active); }, danger: true, disabled: a.active, run: () => removeAccount(server, a) },
    ],
  }); };

  /** `server`: whose accounts the command was made of. */
  const perform = (c: Command, server: string | null) => {
    const d = c.do;
    if (d.kind === "archive") { const w = tree()?.workspaces.find((x) => x.workspace_id === d.id); if (w) archiveClose(w, d.group); }
    else if (d.kind === "view") setView(d.view);
    else if (d.kind === "select") selectPane(d.paneId);
    else if (d.kind === "switch") switchAccount(server, d.account);
    else if (d.kind === "refresh") refetchAccounts();
    else if (d.action === "tab.create" && d.id) newTabOrPick(d.id);
    else if (d.action === "workspace.create") newRepo();
    else runAction(d.action, d.id);
  };
  const paletteItems = createMemo((): PaletteItem[] => {
    const server = accountsServer();
    // Getters: the words are read where the palette shows them, so a lexicon switch or a chat's status keeps these entries.
    // (Of every chat and its status: only while it is shown.)
    return (overlay() !== "palette" ? [] : commands(tree(), accounts()?.accounts ?? [], currentPane())).map((c) => ({ id: c.id, get label() { return c.label; }, get hint() { return c.hint; }, get keys() { return c.keys; }, danger: c.danger, run: () => perform(c, server) }));
  });
  const accountItems = createMemo((): PaletteItem[] => {
    const server = accountsServer();
    return (accounts()?.accounts ?? []).map((a) => {
      const u = usageOf(a);
      return { id: `acc:${a.number}`, label: accountLabel(a), get hint() { return wording.menu.quota(a.active, u.five, u.week); }, keys: `${a.email} ${searchWords((t) => t.entities.identity.word)} ${LEGACY_SEARCH.identity}`, run: () => { if (!a.active) switchAccount(server, a.number); } };
    });
  });
  const waiting = () => (tree()?.agents ?? []).filter((a) => a.agent_status === "blocked").length;
  const jump = () => {
    const next = nextBlockedPane(tree(), currentPane());
    if (next) selectPane(next); else showError(wording.errors.noInput);
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.ctrlKey && !e.altKey && !e.shiftKey && !e.metaKey && e.key === ",") {
      e.preventDefault(); e.stopPropagation();
      if (prefsOpen()) closePrefs(); else openPrefs();
      return;
    }
    // Alt+0 = ALL, Alt+1…9 = the n-th connected server; only with more than one.
    if (e.altKey && !e.ctrlKey && !e.shiftKey && !e.metaKey && /^Digit[0-9]$/.test(e.code) && connected().length > 1 && view() === "deck") {
      const n = Number(e.code.slice(5));
      const s = n === 0 ? "all" : connected()[n - 1]?.id;
      if (s) { e.preventDefault(); e.stopPropagation(); setScope(s); }
      return;
    }
    if (prefsOpen()) return;
    const hk = hotkeyOf(e, overlayOpen());
    if (!hk) return;
    e.preventDefault();
    e.stopPropagation();
    if (hk === "close") closeOverlays();
    else if (hk === "jump") { closeOverlays(); jump(); }
    else if (hk === "palette") { setMenu(null); setOverlay(overlay() === "palette" ? null : "palette"); }
    else if (hk === "accounts") { setMenu(null); setOverlay(overlay() === "accounts" ? null : "accounts"); }
  };

  // Tree events (architecture.md F1–F3) → one `herdr_tree` call 200 ms after
  // the burst ends. The fork's `pane_output_changed` for the pane on screen →
  // `outputTick`, which TerminalView turns into a debounced `pane.read`.
  // (Of a node only that output is asked for: its tree comes with its state.)
  const refetchTreeSoon = debounceTrailing(() => { void refetchTree(); }, 200);
  const [outputTick, setOutputTick] = createSignal(0);
  // Last output time per pane (any pane, not only the one on screen), for
  // ordering the session map by recency. Updated at most once a second per
  // pane so a chatty pane does not re-render the sidebar on every event.
  // Seeded from the Claude transcripts' modified times (real recency, survives
  // a Deck restart) and kept in the webview's storage between reloads.
  const [activity, setActivity] = createSignal<Map<string, number>>(loadActivity());
  // Minute tick for "still active" vs "idle" colouring in the session map.
  const [mapNow, setMapNow] = createSignal(Date.now());
  onMount(() => { const t = setInterval(() => setMapNow(Date.now()), 60_000); onCleanup(() => clearInterval(t)); });
  const bumpActivity = (paneId: string, at: number) => {
    const was = activity().get(paneId) ?? 0;
    if (at - was < 1000) return;
    setActivity((m) => { const n = new Map(m).set(paneId, at); saveActivity(n); return n; });
  };
  // Output events count as activity only for panes without a Claude session:
  // the CLI redraws its status line while idle (timers, token counters), which
  // would keep an idle session "recent". Claude panes take the transcript's
  // mtime below — the time of the last real message, from either side.
  const noteActivity = (paneId: string) => {
    const x = tree()?.panes.find((p) => p.pane_id === paneId);
    if (x?.agent_session?.kind === "id" && x.agent_session.value) return;
    bumpActivity(paneId, Date.now());
  };
  /** Authoritative for Claude panes: set, not max (an old inflated value must not win); `newer`: only a later one. */
  const setTimes = (times: ReadonlyMap<string, number>, newer = false) => setActivity((prev) => {
    const n = new Map(prev);
    let changed = false;
    for (const [pane, ms] of times) if (newer ? ms > (n.get(pane) ?? 0) : n.get(pane) !== ms) { n.set(pane, ms); changed = true; }
    if (changed) saveActivity(n);
    return changed ? n : prev;
  });
  // A node's records say which of its chats something happened in: only those are asked for (mtimeReads.ts).
  const mtimes = createMtimeReads({ read: (server, sids) => api.transcriptMtimes(sids, server), apply: setTimes });
  onCleanup(nodes.onRecords((panes) => mtimes.changed(panes, nodes.peekRecord)));
  createEffect(() => mtimes.live(connected().map((s) => s.id).filter((id) => nodes.statusOf(id)?.state === "live")));
  // The others are polled: after each tree, at most every 10 s, and every 10 s on its own: a chat that keeps
  // talking changes no tree, and a tree change inside the 10 s window would otherwise leave stale times.
  let mtimesAt = 0;
  createEffect(() => { const t = tree(); if (t && Date.now() - mtimesAt >= 10_000) untrack(() => refreshMtimes(t)); });
  onMount(() => { const h = setInterval(() => { const t = tree(); if (t) refreshMtimes(t); }, 10_000); onCleanup(() => clearInterval(h)); });
  function refreshMtimes(t: Tree) {
    const ids = new Set(toAsk());
    if (!ids.size) return;
    mtimesAt = Date.now();
    // Each server is asked for its own sessions: the transcripts are on its machine.
    const perServer = new Map<string, Map<string, string>>();
    for (const x of t.panes) {
      const sid = x.agent_session?.kind === "id" ? x.agent_session.value : null, server = serverOf(x.pane_id);
      if (sid && ids.has(server)) (perServer.get(server) ?? perServer.set(server, new Map()).get(server)!).set(sid, x.pane_id);
    }
    for (const [server, panes] of perServer) api.transcriptMtimes([...panes.keys()], server)
      .then((m) => setTimes(new Map(Object.entries(m).flatMap(([sid, ms]) => { const pane = panes.get(sid); return pane ? [[pane, ms] as const] : []; }))), () => {});
  }

  // Links in rendered markdown (chat, harness viewer) go to the system
  // browser; the webview never navigates away from Deck.
  const onLinkClick = (e: MouseEvent) => {
    const a = (e.target as HTMLElement | null)?.closest("a[href]") as HTMLAnchorElement | null;
    if (!a) return;
    e.preventDefault();
    const href = a.getAttribute("href") ?? "";
    const bot = linkedBot(href);
    if (bot) showBot(bot);
    else if (/^https?:\/\//i.test(href)) api.openExternal(href).catch((er) => showError(String(er)));
  };
  onMount(() => { document.addEventListener("click", onLinkClick, true); onCleanup(() => document.removeEventListener("click", onLinkClick, true)); });

  onMount(() => {
    let un1: (() => void) | undefined, un2: (() => void) | undefined;
    api.onEvent((ev, server) => {
      if (server && down()[server]) { setDown((d) => { const n = { ...d }; delete n[server]; return n; }); void refetchTree(); }
      const outPane = outputPaneOf(ev);
      if (outPane) noteActivity(outPane);
      const route = routeEvent(ev, currentPane());
      if (route === "tree") refetchTreeSoon();
      else if (route === "tick") setOutputTick((n) => n + 1);
    }).then((u) => (un1 = u));
    api.onOffline((server, m) => {
      // (Without a server it is the one of a Rust side that knows only one.)
      setDown((d) => (server ? { ...d, [server]: m } : Object.fromEntries(connected().map((s) => [s.id, m]))));
    }).then((u) => (un2 = u));
    let unS: (() => void) | undefined;
    const refetchServersSoon = debounceTrailing(() => { refetchServers(); }, 150);
    api.onServers(refetchServersSoon).then((u) => (unS = u));
    onCleanup(() => { unS?.(); refetchServersSoon.cancel(); });
    let un3: (() => void) | undefined;
    api.onArchive(() => refetchArchive()).then((u) => (un3 = u));
    const timer = setInterval(() => { void refetchTree(); if (!accountsRead.loading) refetchAccounts(); readLanes(); }, 15000);
    setTimeout(readLanes, 3000);
    void watchSwitches();
    const autoTimer = setInterval(() => { void watchSwitches(); }, 30_000);
    onCleanup(() => clearInterval(autoTimer));
    // A release shows within minutes: every 10 minutes, and when the
    // window comes back to the front (at most once a minute).
    checkUpdate();
    let lastUpdCheck = Date.now();
    const updTimer = setInterval(() => { lastUpdCheck = Date.now(); checkUpdate(); }, 10 * 60_000);
    const onFocusUpd = () => { if (Date.now() - lastUpdCheck > 60_000) { lastUpdCheck = Date.now(); checkUpdate(); } };
    window.addEventListener("focus", onFocusUpd);
    onCleanup(() => window.removeEventListener("focus", onFocusUpd));
    // Capture phase: Deck's keys are decided before xterm's textarea sees them.
    window.addEventListener("keydown", onKey, true);
    onCleanup(() => { un1?.(); un2?.(); un3?.(); clearInterval(timer); clearInterval(updTimer); refetchTreeSoon.cancel(); window.removeEventListener("keydown", onKey, true); clearTimeout(errorTimer); });
  });

  // NOTIFICATIONS (notify.ts): an agent on any connected server that
  // finishes its turn or starts waiting for the user, while its session is
  // not the one in view (or Deck is in the background), raises a Windows
  // notification and/or a sound. Deck then offers that session beside the
  // tabs; it never opens it by itself.
  const [notifySettings, setNotifySettings] = createSignal<NotifySettings>(loadNotify());
  const sounds = { done: new Audio(doneSound), request: new Audio(requestSound) };
  const [offer, setOffer] = createSignal<{ pane: string; kind: NotifyKind } | null>(null);
  createEffect(() => { if (offer()?.pane === currentPane()) setOffer(null); });
  const look = () => ({ focused: typeof document !== "undefined" && document.hasFocus(), selected: currentPane(), deckView: view() === "deck" });
  /** Where the user is to look: a worker's question stands in the chat at the top of its chain. */
  const placeOf = (a: Alert) => (a.kind === "request" ? leadOf(owners(), a.pane) : a.pane);
  const isForUser = (a: Alert) => isTheirs(a, (pane) => leadOf(owners(), pane)) && shouldNotify(notifySettings(), a.kind, placeOf(a), look());
  /** Tells the user of all of these at once; `again`: the same as before, whose notification failed. Fails when it is not shown. */
  const tell = (news: Alert[], again = false): Promise<unknown> => untrack(() => {
    const list = alertsOf(news), ix = fullIndex();
    const first = list.find((a) => a.kind === "request") ?? list[list.length - 1];
    if (!first) return Promise.resolve();
    const agent = ix.agents.get(first.pane), pane = placeOf(first);
    const srv = connected().length > 1 ? ` @ ${connected().find((x) => x.id === serverOf(pane))?.name ?? serverOf(pane)}` : "";
    const { title, body } = list.length === 1 ? notifyText(first, `${agent ? agentName(fullTree(), agent) : pane}${srv}`)
      : wording.alerts.several(list.filter((a) => a.kind === "request").length, list.filter((a) => a.kind === "done").length);
    if (!again) {
      if (pane !== currentPane()) setOffer({ pane, kind: first.kind });
      if (notifySettings().sound) { const a = sounds[first.kind]; a.currentTime = 0; a.play().catch(() => {}); }
    }
    return api.notify(title, body);
  });
  // A node says itself what is new since the user was last told, also after Deck was away: all that
  // comes together is one notification. It repeats it until it is told that they know (newsTeller.ts).
  const alertOf = ({ server, news: x }: Item): Alert => ({ pane: tagId(server, x.pane_id), kind: x.what === "ask" ? "request" : "done", answers: x.count });
  const teller = createNewsTeller({
    verdict: (x) => untrack(() => { const a = alertOf(x); return !fullIndex().panes.has(a.pane) ? "wait" : isForUser(a) ? "show" : "drop"; }),
    show: (items, again) => tell(items.map(alertOf), again),
    told: nodes.told,
  });
  createEffect(() => {
    fullIndex(); // a chat it waits for may be there now
    teller.look(connected().map(({ id }) => ({ server: id, live: nodes.statusOf(id)?.state === "live", news: nodes.newsOf(id) })));
  });
  onCleanup(teller.stop);
  // The others only show how their agents are: what changed since the last look.
  let lastStatus = new Map<string, AgentStatus>();
  createEffect(() => {
    const ids = new Set(toAsk());
    const now = new Map<string, AgentStatus>();
    if (ids.size) for (const a of fullTree()?.agents ?? []) {
      if (!ids.has(serverOf(a.pane_id))) continue;
      const l = agentOf(a.pane_id);
      now.set(a.pane_id, l ? agentStatus(l) : a.agent_status);
    }
    const changes = transitions(lastStatus, now);
    lastStatus = now;
    const theirs = untrack(() => changes.filter((a) => fullIndex().panes.has(a.pane) && isForUser(a)));
    if (theirs.length) tell(theirs).catch(() => {});
  });
  // The bots' questions (#121): each new one once, and one alert for all that came together; none while their panel is in view.
  let toldBots: ReadonlyMap<string, ReadonlySet<string>> = new Map();
  createEffect(() => {
    const { told, fresh } = news(toldBots, bots.nodes());
    toldBots = told;
    if (!fresh.length) return;
    untrack(() => {
      const s = notifySettings();
      if (!s.request || (document.hasFocus() && view() === "deck" && dock().open === "constructs")) return;
      const [d] = fresh;
      const { title, body } = fresh.length === 1 ? wording.alerts.decision(`${d.botName}${connected().length > 1 ? ` @ ${d.nodeName}` : ""}`, wording.decide.kinds[d.kind], d.ask.slice(0, 160)) : wording.alerts.decisions(fresh.length);
      api.notify(title, body).catch(() => {});
      if (s.sound) { sounds.request.currentTime = 0; sounds.request.play().catch(() => {}); }
    });
  });
  // The same for the tasks (#142).
  let toldTasks: ReadonlyMap<string, ReadonlySet<string>> = new Map();
  createEffect(() => {
    const { told, fresh } = taskNews(toldTasks, work.nodes());
    toldTasks = told;
    if (!fresh.length) return;
    untrack(() => {
      const s = notifySettings();
      if (!s.request || (document.hasFocus() && view() === "deck" && dock().open === "tasks")) return;
      const { title, body } = fresh.length === 1 ? wording.work.alert(fresh[0].nodeName, fresh[0].t.title.slice(0, 160)) : wording.work.alerts(fresh.length);
      api.notify(title, body).catch(() => {});
      if (s.sound) { sounds.request.currentTime = 0; sounds.request.play().catch(() => {}); }
    });
  });
  /** The offered session while it is open and in the shown scope. */
  const offerShown = () => { const o = offer(); return o && treeIndex().panes.has(o.pane) ? { ...o, name: paneName(treeIndex(), o.pane) } : null; };

  const activeAccount = () => accounts()?.accounts.find((a) => a.active);
  let deckTab: HTMLButtonElement | undefined;
  const anyDown = () => connected().some((s) => isDown(s.id));
  // ---- RIG CONTROL: what each deck-server says about itself, and its reboot ----
  const [rigInfo, setRigInfo] = createSignal<Record<string, RigInfo>>({});
  const [rigPhase, setRigPhase] = createSignal<Record<string, RigPhase>>({});
  const [rebootAsk, setRebootAsk] = createSignal<string[] | null>(null);
  const rigIds = createMemo(() => connected().filter((s) => s.kind === "deck-server" && !isDown(s.id)).map((s) => s.id), [], { equals: (a, b) => a.join("|") === b.join("|") });
  const readRigs = (ids: string[]) => Promise.all(ids.map((id) => api.machine<RigInfo>(id, "deck.server.info")
    // A deck-server too old for this call cannot reboot itself either; a lost link keeps the last answer.
    .catch((e) => (/unknown variant|invalid request/.test(String(e)) ? { version: "", updates: false } as RigInfo : null))
    .then((i) => { if (i) setRigInfo((s) => ({ ...s, [id]: i })); })));
  createEffect(() => { readRigs(rigIds()); });
  // Another Deck may have synced, or the server restarted by itself.
  const rigTimer = setInterval(() => readRigs(rigIds()), 60_000);
  onCleanup(() => clearInterval(rigTimer));
  const setPhase = (id: string, ph?: RigPhase) => setRigPhase((s) => { const n = { ...s }; if (ph) n[id] = ph; else delete n[id]; return n; });
  const rigs: Rigs = {
    info: (id) => rigInfo()[id],
    phase: (id) => rigPhase()[id],
    reboot: (id) => {
      if (rigPhase()[id]?.state === "rebooting") return;
      setPhase(id, { state: "rebooting" });
      rebootRig((m) => api.machine<RigInfo>(id, m), sleep)
        .then(async (i) => { setRigInfo((s) => ({ ...s, [id]: i })); setPhase(id, { state: "restored" }); await sleep(6000); if (rigPhase()[id]?.state === "restored") setPhase(id); })
        .catch((e) => setPhase(id, { state: "failed", error: String(e).replace(/^Error: /, "") }));
    },
  };
  const rebootPending = () => connected().some((s) => needsReboot(rigInfo()[s.id]));
  // ---- UPDATES: Deck's channel goes to every deck-server; each checks and installs by itself ----
  const [updPhase, setUpdPhase] = createSignal<Record<string, RigPhase>>({});
  const [checking, setChecking] = createSignal(false);
  const setUpd = (id: string, ph?: RigPhase) => setUpdPhase((s) => { const n = { ...s }; if (ph) n[id] = ph; else delete n[id]; return n; });
  const checkNode = (id: string) => api.machine<RigInfo>(id, "deck.server.update.check", { channel: channel() })
    .then((i) => { setRigInfo((s) => ({ ...s, [id]: i })); });
  const checkAll = () => {
    if (checking()) return;
    setChecking(true);
    // Deck-servers older than this are left alone: they update by themselves.
    const nodes = rigIds().filter((id) => rigInfo()[id]?.update && updPhase()[id]?.state !== "rebooting");
    nodes.forEach((id) => setUpd(id));
    void Promise.allSettled([checkUpdate(), ...nodes.map(checkNode)]).finally(() => setChecking(false));
  };
  // Told once per server and channel, so two Decks on different channels do not fight over a server.
  const told = new Set<string>();
  createEffect(() => {
    const c = channel();
    for (const id of rigIds()) {
      const key = `${id}|${c}`;
      if (told.has(key) || !needsChannel(rigInfo()[id], c)) continue;
      told.add(key);
      checkNode(id).catch(() => told.delete(key));
    }
  });
  const updatePending = () => (!devBuild && !!deckUpdate().offer) || connected().some((s) => !isDown(s.id) && nodeOffer(rigInfo()[s.id]));
  const updates: Updates = {
    pending: updatePending,
    channel,
    setChannel: (c) => {
      if (c === channel()) return;
      saveChannel(c);
      told.clear();
      setDeckUpdate((s) => ({ ...s, offer: null, checked: false, error: null }));
      setChannelRaw(c);
      void checkUpdate();
    },
    deck: deckUpdate,
    deckBuild: buildLine(__DECK_VERSION__, __DECK_COMMIT__, import.meta.env.DEV),
    get deckBlock() { return devBuild ? wording.updates.devBuild : null; },
    installDeck: installUpdate,
    phase: (id) => updPhase()[id],
    installNode: (id) => {
      if (updPhase()[id]?.state === "rebooting") return;
      setUpd(id, { state: "rebooting" });
      installOnRig((m) => api.machine<RigInfo>(id, m), sleep)
        // What is to be told of the bots stays until the next look.
        .then(async ({ bots, ...i }) => { setRigInfo((s) => ({ ...s, [id]: i })); setUpd(id, { state: "restored", bots }); await sleep(6000); if (!bots && updPhase()[id]?.state === "restored") setUpd(id); })
        .catch((e) => setUpd(id, e instanceof UpdatePostponed ? { state: "postponed", by: e.by } : { state: "failed", error: String(e).replace(/^Error: /, "") }));
    },
    chatName: (id, pane) => paneName(fullIndex(), tagId(id, pane)) || pane,
    check: checkAll,
    checking,
  };
  /** SYNC wrote to these machines: offer the reboot for those whose server runs sessions on the old harness. */
  const harnessApplied = async (ids: string[]) => {
    const known = ids.filter((id) => rigIds().includes(id));
    await readRigs(known);
    const ask = known.filter((id) => needsReboot(rigInfo()[id]));
    if (ask.length) setRebootAsk(ask);
  };
  const scopeBad = () => (shown() === "all" ? anyDown() : isDown(shown()));
  const scopeLabel = () => {
    const s = shown();
    if (s === "all") return wording.title.all(connected().filter((x) => !isDown(x.id)).length, connected().length);
    const name = connected().find((x) => x.id === s)?.name ?? s;
    return isDown(s) ? wording.title.offlineScope(name) : name;
  };
  const linkBad = () => !connected().length || connected().every((s) => isDown(s.id));
  const linkLabel = () => {
    const c = connected();
    if (!servers()) return wording.common.connecting;
    if (!c.length) return lexicon.empty.activeLinks;
    const mark = c.length === 1 ? nodeMark(c[0].id) : null;
    if (c.length === 1) return `${wording.title.link(c[0].kind, isDown(c[0].id))}${mark ? ` · ${mark.text}` : ""}`;
    const up = c.filter((s) => !isDown(s.id)).length;
    return wording.title.links(up, c.length);
  };
  const win = getCurrentWindow();

  // WebView2's own context menu (back, reload, print, inspect…) has nothing
  // for Deck: every surface that has actions opens its own menu, the rest
  // gets none. Text fields keep the browser's cut/copy/paste menu.
  const noBrowserMenu = (e: MouseEvent) => {
    const t = e.target as HTMLElement | null;
    const editable = t?.closest("input, textarea, [contenteditable]") && !t?.closest(".xterm");
    if (!editable) e.preventDefault();
  };

  return (
    <div class="frame" style={{ "grid-template-columns": view() === "deck" ? `${sideWidth()}px 1fr ${dockColumn()}px` : `${sideWidth()}px 1fr` }} onContextMenu={noBrowserMenu}>
      <Show when={view() === "deck" && dock().open}><div class="side-grip right" style={{ right: `${STRIP + hacksWidthRaw() - 3}px` }} onPointerDown={startHacksDrag} onDblClick={() => { setHacksWidthRaw(SIDE_MIN); remember("deck.hacksWidth", null); }} title="drag to resize · double-click resets" /></Show>
      <Show when={view() === "deck"}><div class="side-grip" style={{ left: `${sideWidth() - 3}px` }} onPointerDown={startSideDrag} onDblClick={() => { setSideWidth(SIDE_MIN); remember("deck.sideWidth", null); }} title="drag to resize · double-click resets" /></Show>
      <header class="titlebar" data-tauri-drag-region>
        <div class="vtabs">
          <button ref={deckTab} class={`vtab deck ${view() === "deck" ? "on" : ""}`}
                  aria-haspopup={view() === "deck" ? "menu" : undefined} aria-expanded={view() === "deck" ? srvMenu() : undefined} aria-controls={srvMenu() ? "srv-menu" : undefined}
                  title={view() === "deck" ? wording.title.scope : undefined}
                  onClick={() => (view() === "deck" ? setSrvMenu(!srvMenu()) : setView("deck"))}
                  onKeyDown={(e) => { if (view() === "deck" && (e.key === "ArrowDown" || e.key === "Enter" || e.key === " ")) { e.preventDefault(); setSrvMenu(true); } }}>
            <span class="vname"><i class="vseal" data-view="deck" aria-hidden="true" /> {lexicon.sections.app}</span>
            <Show when={!connected().length && servers()}><span class="scope bad">{lexicon.empty.activeLinks}</span></Show>
            <Show when={connected().length > 1 || shown() !== "all"}><span class={`scope ${scopeBad() ? "bad" : ""}`}>{scopeLabel()}</span></Show>
            <Show when={view() === "deck"}><span class="car">▾</span></Show>
          </button>
          <button class={`vtab ${view() === "harness" ? "on" : ""}`} onClick={() => setView("harness")} title={wording.title.loadout}><span class="vname"><i class="vseal" data-view="loadout" aria-hidden="true" /> {lexicon.sections.loadout}</span></button>
          <button class={`vtab ${view() === "uplink" ? "on" : ""}`} onClick={() => setView("uplink")} title={wording.title.uplink}><span class="vname"><i class="vseal" data-view="uplink" aria-hidden="true" /> {lexicon.sections.uplink}{unseenUpdates() ? ` · ${unseenUpdates()}` : ""}</span></button>
          <button class={`vtab ${view() === "archive" ? "on" : ""}`} onClick={() => setView("archive")} title={wording.title.archives}><span class="vname"><i class="vseal" data-view="archive" aria-hidden="true" /> {lexicon.sections.archives}{archiveClosed() ? ` · ${archiveClosed()}` : ""}</span></button>
          <button class={`vtab ${view() === "telemetry" ? "on" : ""}`} onClick={() => setView("telemetry")} title={wording.title.telemetry}><span class="vname"><i class="vseal" data-view="telemetry" aria-hidden="true" /> {lexicon.sections.telemetry}</span></button>
        </div>
        <span class={`micro link ${linkBad() ? "bad" : ""}`} title={connected().map((s) => `${s.name}: ${errorOf(s.id) ?? s.status.state}${nodeMark(s.id) ? ` · ${nodeMark(s.id)!.title}` : ""}`).join("\n")}>{linkLabel()}</span>
        <Reveal as="menu" when={actionError()}>{(m) => <span class="micro toast" title={m()}>✕ {m()}</span>}</Reveal>
        <span class="sp" />
        <Pulse tree={tree()} />
        <button class="gear" title={wording.title.config} aria-label={wording.title.configState(anyDown(), offered().some((s) => s.new), rebootPending(), updatePending())} onClick={() => (prefsOpen() ? closePrefs() : openPrefs())}>
          <span aria-hidden="true">⚙</span>
          <Show when={rebootPending() || updatePending()}><Warn title={[rebootPending() && wording.title.rebootPending, updatePending() && wording.title.updates].filter(Boolean).join("\n")} /></Show>
          <Show when={anyDown()}><i class="pip bad" /></Show>
          <Show when={!anyDown() && offered().some((s) => s.new)}><i class="pip new" /></Show>
        </button>
        <Clock />
        <div class="win">
          <button onClick={() => win.minimize()}>—</button>
          <button onClick={() => win.toggleMaximize()}>▢</button>
          <button onClick={() => win.close()}>✕</button>
        </div>
      </header>

      <Show when={view() === "harness"}>
        <HarnessView nodes={catalogNodes()} asked={askedItem()} onAsked={() => setAskedItem(null)} onTask={showTask} sources={harnessSources()} groups={groups()} onGroups={saveGroups} onRefresh={() => refetchHarness()} onPersonalMenu={harnessMenu} machines={syncMachines()} onApplied={harnessApplied} reposOf={(id) => (harnessOf(id) ?? []).filter((r) => !r.personal && r.exists).map((r) => ({ key: r.key, name: r.name, root: r.root }))} />
      </Show>
      <Show when={view() === "uplink"}>
        <UplinkView sources={uplinkSources()} fresh={freshPulls()} error={uplinkError()} onRemove={(id) => api.uplinkRemove(id).then((r) => setUplink(r.updates)).catch((e) => setUplinkError(String(e)))} onRefresh={() => { void scanPulls().then(() => refetchUplink()); }} />
      </Show>
      <Show when={view() === "archive"}>
        <ArchiveView sources={archiveSources()} busy={archiveBusy()} error={archiveError()} onRestore={archiveRestore} onDeleteMany={archiveDeleteMany} onSummarize={archiveSummarize} onRefresh={() => refetchArchive()} groups={groups()} onGroups={saveGroups} />
      </Show>
      <Show when={view() === "telemetry"}>
        <TelemetryView servers={viewServers()} />
      </Show>
      <Show when={view() === "deck"}>
      <Sidebar
        tree={tree()}
        accounts={accounts()}
        accountsError={ofShown(accountsError())?.message ?? null}
        // (0: another node's, so that none here can start.)
        switching={switching() && (ofShown(switching())?.number ?? 0)}
        switchError={ofShown(switchError())}
        selectedPane={currentPane()}
        activity={activity()}
        now={mapNow()}
        gitSync={gitSync()}
        bookmarks={shownMarks()}
        onUnmark={toggleBookmark}
        isOffline={isDown}
        onSelectPane={selectPane}
        onSwitchAccount={(n) => switchAccount(accountsServer(), n)}
        onRefreshAccounts={() => refetchAccounts()}
        accountsServer={accountsServerName()}
        onAddAccount={() => setAddAccountFor(accountsServer())}
        onReloginAccount={(email) => { setReloginEmail(email); setAddAccountFor(accountsServer()); }}
        onWorkspaceMenu={workspaceMenu}
        onTabMenu={tabMenu}
        onPaneMenu={paneMenu}
        onRepoMenu={repoMenu}
        onAccountMenu={accountMenu}
        onNewRepo={newRepo}
        onNewWorktree={(repo, root, server) => setWtBox({ repo, root, server: server ?? null })}
        sections={sections()}
        empty={servers() && !connected().length ? () => (
          <div class="first-run">
            <div class="plate">{wording.firstRun.title}</div>
            <For each={offered()} fallback={<div class="row micro">{servers()?.scanned ? wording.firstRun.none : wording.firstRun.looking}</div>}>{(s) => (
              <div class="row" title={s.status.error ?? s.address} onClick={() => connectServer(s.id)}>
                <span class={`dot ${dotOf(s)}`} />
                <span class="nm">{s.name}</span>
                <span class="kind">{s.kind.toUpperCase()}</span>
                <Button variant="primary" size="compact" onClick={(e) => { e.stopPropagation(); connectServer(s.id); }}>{lexicon.actions.link.establish}</Button>
              </div>
            )}</For>
            <Button onClick={openPrefs} icon="⚙">{lexicon.sections.deckConfig}</Button>
          </div>
        ) : undefined}
        onNewTab={newTabOrPick}
        onSplit={(paneId) => runAction("pane.split", paneId, { direction: "right" })}
        onNewMain={newMain}
        onNewRun={newRunIn}
        mainRetry={mainRetry()}
        onRetryMain={() => { const r = mainRetry(); if (r) void assignMain(r.pane); }}
      />

      <main class="main">
        <TabBar tree={tree()} selectedPane={currentPane()} onSelectPane={setSelectedPane} onTabMenu={tabMenu} menuOpen={!!menu()} onNewTab={newTabOrPick}
          marked={isMarked(marks(), currentPane())} onMark={toggleBookmark}
          back={previous() ? paneName(treeIndex(), previous()!) : null} onBack={goBack}
          offer={offerShown()} onOffer={selectPane} onDropOffer={() => setOffer(null)} />
        <Show when={currentPane()} fallback={<div class="empty">{wording.firstRun.noPane}</div>}>
          {(id) => (
            <Show when={headless(id())} fallback={
              <Show when={!termPanes().has(id()) && claudeSession(id())}
                fallback={<TerminalView paneId={id()} tree={tree()} outputTick={outputTick()} onMenu={setMenu} chat={claudeSession(id()) ? () => setPaneView(id(), "chat") : undefined} />}>
                {(sid) => <ChatView paneId={id()} sessionId={sid()} tree={tree()} outputTick={outputTick()} harness={harnessOf(serverOf(id()))} onTerminal={() => setPaneView(id(), "term")} />}
              </Show>
            }>
              <ChatView paneId={id()} sessionId={claudeSession(id()) ?? ""} tree={tree()} outputTick={outputTick()} harness={harnessOf(serverOf(id()))} agent={() => agentOf(id())} node={() => nodes.statusOf(serverOf(id()))} mark={() => nodeMark(serverOf(id()))} crewAsks={() => crewAsks(id())}
                onOpenRun={selectPane} onRunsChanged={() => { void refetchTree(); refetchArchive(); }} onRestoring={(server, on) => { if (on) restoring.add(server); else restoring.delete(server); }} fiveHourPct={(() => { const act = serverOf(id()) === accountsServer() ? accounts()?.accounts.find((x) => x.active) : undefined; return act ? usageOf(act).five : null; })()}
                machine={connected().find((s) => s.id === serverOf(id()))?.name}
                signIn={() => (
                  // Shown while `signInNeeded` holds; the card itself is created once,
                  // so polling (accounts every 15 s, agent events) cannot reset a
                  // sign-in that waits for its code. Another chat gets a card of its own.
                  <Show when={signInNeeded(id()) && id()} keyed>
                    {(pane) => <SignInCard server={serverOf(pane) || null} where={accountsServerName()} activate onDone={(list) => { markSignedIn(pane); takeAccounts(serverOf(pane), list); refetchAccounts(); api.command(pane, "restart").catch(() => {}); }} />}
                  </Show>
                )} />
            </Show>
          )}
        </Show>
        <Show when={offline() && connected().length ? offline() : null}>{(m) => <div class="offline">◇ {wording.title.allOffline(connected().length > 1)} — {m()}</div>}</Show>
      </main>
      <SideDock width={hacksWidthRaw()} over={dockOver()} notes={{ quickhacks: { count: hackSources().reduce((n, s) => n + s.data.hacks.length, 0) }, constructs: noteOf(bots.nodes()), tasks: taskNote(work.nodes()) }}>{(tab) => (
      <Show when={tab !== "tasks"} fallback={<Tasks store={work} asked={askedTask()} onAsked={() => setAskedTask(null)} onItem={showItem} pane={currentPane() ?? undefined} onOpenPane={selectPane} hasPane={(id) => treeIndex().panes.has(id)} />}>
      <Show when={tab === "quickhacks"} fallback={<Constructs store={bots} asked={askedBot()} onAsked={() => setAskedBot(null)} mains={mainChats()} onOpenPane={selectPane} hasPane={(id) => treeIndex().panes.has(id)} onMenu={(e, title, items) => { e.stopPropagation(); setMenu({ x: e.clientX, y: e.clientY, title, items }); }}
        onNewMain={() => { const t = targetServer(); if (t !== null) newMain(t); else showError(wording.errors.noLinks); }}
        onSend={async (pane, text) => { await api.command(pane, "send", { text }); selectPane(pane); }} />}>
      <QuickHacks hacks={hacksSaved()?.hacks ?? []} sources={hackSources()}
        view={hacksView()} onView={setHacksView}
        onSave={(hacks) => saveHacks({ ...hacksSaved(), hacks, collapsed: hacksSaved()?.collapsed ?? false })}
        onOpenPane={(id) => { setSelectedPane(id); refetchTree(); }} onError={showError} onHackMenu={hackMenu} />
      </Show>
      </Show>
      )}</SideDock>
      </Show>

      <KeyBar tree={tree()} selectedPane={currentPane()} account={activeAccount()} waiting={waiting()}
        server={(() => { const id = accountsServer(); const s = connected().find((x) => x.id === id); return s ? { name: s.name, kind: s.kind, version: s.status.version ?? null } : undefined; })()} />

      <Reveal as="window" when={moveAsked()}>{(m) => {
        const end = (yes: boolean) => { const { answer } = m(); setMoveAsked(null); answer(yes); };
        return <MoveBox asked name={m().name} from={m().from} to={m().to} onGo={() => end(true)} onClose={() => end(false)} />;
      }}</Reveal>
      <Reveal as="menu" when={menu()}>{(m) => <ContextMenu menu={m()} onClose={() => setMenu(null)} />}</Reveal>
      <Reveal as="menu" when={srvMenu() && view() === "deck"}>
        <div class="srv-anchor" style={{ left: `${deckTab?.getBoundingClientRect().left ?? 0}px`, top: `${deckTab?.getBoundingClientRect().bottom ?? 40}px` }}>
          <ServerMenu connected={connected()} offered={offered()} scope={shown()} panes={panesOf} mark={nodeMark}
            onScope={setScope} onConnect={connectServer} onManage={openPrefs} onClose={() => { setSrvMenu(false); deckTab?.focus(); }} />
        </div>
      </Reveal>
      <Reveal as="window" when={rebootAsk()}>{(ids) => (
        <RebootDialog servers={connected().filter((s) => ids().includes(s.id))} rigs={rigs} onClose={() => setRebootAsk(null)} />
      )}</Reveal>
      <Reveal as="window" when={prefsOpen()}>
        <Prefs rigs={rigs} updates={updates} view={servers()} panes={panesOf} scanning={scanning()} error={prefsError() && nativeError(prefsError()!)} onScan={scanServers}
          onConnect={connectServer} onDisconnect={(id) => serverCall(api.serverDisconnect(id))} onStop={(id) => serverCall(api.serverStop(id))}
          onRename={(id, name) => serverCall(api.serverRename(id, name))}
          onForget={(id) => serverCall(api.serverForget(id))} onRemoveHost={(m) => serverCall(api.serverRemoveHost(m))}
          onProbe={api.serverProbe} onAddHost={(u, h, port, sockets) => api.serverAddHost(u, h, port, sockets).then((v) => { setServers(v); setPrefsError(null); })}
          active={accountsServer()} notify={notifySettings()} onNotify={(n) => { setNotifySettings(n); saveNotify(n); }}
          onTestSound={(k) => { const a = sounds[k]; a.currentTime = 0; a.play().catch(() => {}); }}
          accountPages={accountPages() ?? []} onAutoSwitch={saveAutoSwitch}
          chatDefaults={chatDefaults()} onChatDefaults={(d) => { setChatDefaults(d); saveChatDefaults(d); }}
          models={nodes.modelNames()} nodeMark={nodeMark}
          onClose={closePrefs} />
      </Reveal>
      <Reveal as="window" when={newTabFor()}>{(t) => { const target = t(), opener = document.activeElement as HTMLElement | null; return <NewTabBox initial={remembered("deck.newTabKind") ?? "claude"} onPick={(k) => openTab(target, k)} onClose={() => { setNewTabFor(null); focusSoon(() => opener); }} />; }}</Reveal>
      <Reveal as="window" when={repoBox()}><NewRepoBox known={knownRepos()} onPick={openRepo} onClose={() => { setRepoBox(false); setMainIntent(false); }} check={checkFolder} create={createFolder}
        where={repoServerName()} remote={isRemote(repoTarget())} loading={isRemote(repoTarget()) && remoteFolders() === null}
        server={repoTarget()} cloneable={onDeckServer(repoTarget())} /></Reveal>
      <Reveal as="window" when={xfer()}>{(x) => (
        <TransferDialog mode={x().mode} scope={x().scope} repo={x().repo} branch={x().branch} session={x().session} from={x().from} to={x().to}
          state={xferState()} onStart={startTransfer} onClose={() => setXfer(null)} />
      )}</Reveal>
      <Reveal as="window" when={hx()}>{(x) => (
        <HarnessTransferDialog mode={x().mode} items={x().items} only={x().only} from={x().from} to={x().to}
          state={hxState()} onStart={startHarnessTransfer} onClose={() => setHx(null)} />
      )}</Reveal>
      <Reveal as="window" when={wtBox()}>{(w) => { const t = w(); return <NewWorktreeBox repo={t.repo} onCreate={(b, base) => createWorktree(t.root, b, base, t.server)} onClose={() => setWtBox(null)} />; }}</Reveal>
      <Reveal as="window" when={ask()}>{(q) => <PromptBox title={q().title} value={q().value} placeholder="name" ok={q().ok} onClose={() => setAsk(null)} />}</Reveal>
      <Reveal as="window" when={iconHack()}>{(h) => {
        const id = h().id;
        return <IconPalette hack={h()} onPick={(icon) => changeHacks((all) => withIcon(all, id, icon))}
          onClose={() => { setIconFor(null); focusSoon(() => document.querySelector<HTMLElement>(`[data-hack="${CSS.escape(id)}"]`)); }} />;
      }}</Reveal>
      <Reveal as="window" when={overlay() === "palette"}><Palette title={lexicon.sections.commandInterface} items={paletteItems()} onClose={() => setOverlay(null)} /></Reveal>
      <Reveal as="window" when={overlay() === "accounts"}><Palette title={lexicon.sections.identities} items={accountItems()} digits onClose={() => setOverlay(null)} /></Reveal>
      <Reveal as="window" when={addAccountFor() !== undefined}>
        <AddIdentityDialog server={addAccountFor() ?? null} where={nodeName(addAccountFor() ?? null)} again={reloginEmail()}
          onAdded={(server, list) => { takeAccounts(server, list); refetchAccounts(); }} onClose={() => { setAddAccountFor(undefined); setReloginEmail(null); }} />
      </Reveal>
    </div>
  );
}

/**
 * + ADD IDENTITY: the Claude sign-in card in a dialog. While the card starts or finishes
 * a sign-in, Esc and the backdrop do not close it. A sign-in that finishes after this
 * dialog closed still updates the list, but no longer closes anything (a dialog opened
 * again meanwhile is another one).
 */
function AddIdentityDialog(p: { server: string | null; where: string | undefined; again?: string | null; onAdded: (server: string | null, list: AccountList) => void; onClose: () => void }) {
  const [busy, setBusy] = createSignal(false);
  // Of the node it was opened for, also when it is on its way out.
  const { server, where } = untrack(() => ({ server: p.server, where: p.where }));
  let open = true;
  onCleanup(() => { open = false; });
  return (
    <Dialog onClose={() => p.onClose()} busy={busy()} class="signin-box">
      <SignInCard server={server} where={where} onBusy={setBusy}
        title={p.again ? wording.signIn.againTitle : lexicon.actions.identity.add}
        intro={p.again ? wording.signIn.again(p.again) : wording.signIn.another}
        onDone={(list) => { p.onAdded(server, list); if (open) p.onClose(); }} onCancel={() => p.onClose()} />
    </Dialog>
  );
}
