import type { UnlistenFn } from "@tauri-apps/api/event";
import { accountName, type AutoSwitch, type Switched } from "./accountPrefs";
import { invoke, listen } from "./tauri";
import type { Reports } from "./reports";
import { splitId, tagDeep, tagId, type Probed, type ServersView } from "./servers";
import type { Fate } from "./confirm";
import { NotConfirmed, tagTree, type ChatEvent, type Directory, type LaneInfo, type NodeEvent, type NodeWhole, type Outcome, type Told } from "./node";

export type AgentStatus = "idle" | "working" | "blocked" | "done" | "unknown";

export interface Workspace {
  workspace_id: string;
  number: number;
  label: string;
  focused: boolean;
  pane_count: number;
  tab_count: number;
  active_tab_id: string;
  agent_status: AgentStatus;
  tokens?: Record<string, string>;
  worktree?: { repo_key: string; repo_name: string; branch?: string; is_linked_worktree?: boolean; checkout_path?: string } | null;
}
export interface Tab {
  tab_id: string;
  workspace_id: string;
  number: number;
  label: string;
  focused: boolean;
  pane_count: number;
  agent_status: AgentStatus;
}
export interface Pane {
  pane_id: string;
  terminal_id: string;
  workspace_id: string;
  tab_id: string;
  focused: boolean;
  cwd?: string | null;
  label?: string | null;
  agent?: string | null;
  display_agent?: string | null;
  title?: string | null;
  agent_status: AgentStatus;
  tokens?: Record<string, string>;
  /** The agent's own session identity (Claude Code: `{kind:"id", value:<uuid>}`), when Herdr detected one. */
  agent_session?: { source?: string; agent?: string; kind?: string; value?: string } | null;
}
export interface Agent {
  terminal_id: string;
  name?: string | null;
  agent?: string | null;
  display_agent?: string | null;
  agent_status: AgentStatus;
  tokens?: Record<string, string>;
  workspace_id: string;
  tab_id: string;
  pane_id: string;
  focused: boolean;
}
/**
 * What a deck-server says about a chat's part in orchestration (ADR 0011):
 * flagged MAIN or not, and which chat started it. Only a server that knows
 * orchestrators lists its chats here.
 */
export interface Role {
  pane_id: string;
  main: boolean;
  started_by?: string | null;
  /** Its last finished turn ended on an error (cleared when a new turn starts). */
  failed?: boolean;
}
export interface Tree {
  workspaces: Workspace[]; tabs: Tab[]; panes: Pane[]; agents: Agent[]; roles?: Role[];
  /** One server's tree: that server knows orchestrators (even with no chat yet). */
  orchestra?: boolean;
  /** A merged tree: the servers (ids) that know orchestrators. */
  orchestras?: string[];
}
/** The trees of the servers that were asked, and why those that failed did. */
export interface Trees { trees: Record<string, Tree>; down: Record<string, string> }

/** One Claude Code account of a server's machine (deck-server's `deck.accounts.list`, shaped like `cswap list --json`). */
export interface Account {
  number: number;
  email: string;
  alias?: string;
  organizationName?: string | null;
  active: boolean;
  usageStatus?: string;
  usage?: AccountUsage;
  lastGoodUsage?: AccountUsage;
}
export interface AccountUsage {
  fiveHour?: { pct: number; countdown?: string };
  sevenDay?: { pct: number; countdown?: string };
  scoped?: { name: string; pct: number; countdown?: string }[];
}
export interface AccountList {
  activeAccountNumber: number | null;
  accounts: Account[];
  /** False: the server keeps no accounts (a stock Herdr). */
  managed?: boolean;
  /** The machine has a live Claude login its agents run under. */
  signedIn?: boolean;
  /** After a sign-in: the number of the account it stored. */
  added?: number;
  /** The server's last AUTO-SWITCH decision (`deck.accounts.switched`). */
  switched?: Switched;
}
/** What a server without accounts (stock Herdr) shows. */
export const UNMANAGED: AccountList = { managed: false, activeAccountNumber: null, accounts: [] };

/**
 * One event from Herdr's `events.subscribe` stream, forwarded as-is by the
 * Rust pump on `herdr://event`. `event` is the variant name in snake_case
 * (`pane_updated`, `workspace_created`, …) and the remaining fields are that
 * variant's payload — e.g. `pane_updated` carries `pane: PaneInfo` and is
 * metadata, not output. See docs/architecture.md F1–F3. Routing: `src/events.ts`.
 */
export type HerdrEvent = { event: string; [k: string]: unknown };

export type TreeAction = "workspace.create" | "workspace.close" | "workspace.rename" | "tab.create" | "tab.close" | "tab.rename" | "pane.close" | "pane.split" | "pane.rename";
export type ActionOptions = { cwd?: string; label?: string; close_group?: boolean; direction?: "right" | "down" };

/**
 * `pane.read` reply. `revision` is the fork's content counter (0 upstream).
 * `cursor` and `alternate_screen` are fork additions (M2): `cursor.line` is
 * the cursor's row as an index into the lines of `text` (absent when the
 * server cannot tell), so the view places a real cursor instead of guessing.
 */
export interface PaneRead {
  text: string;
  revision: number;
  cursor?: PaneCursor | null;
  alternate_screen?: boolean;
}
export interface PaneCursor {
  line?: number | null;
  col: number;
  visible: boolean;
  /** DECSCUSR 0–6; 0 = terminal default. */
  shape: number;
}

// DEV-only call counters for manual checks: Tauri `invoke` is not visible in the
// DevTools Network tab, so inspect `window.__deckCalls` in the webview console.
declare global { interface Window { __deckCalls?: Record<string, number> } }
export const callCounts: Record<string, number> = {};
const count = (name: string) => {
  if (!import.meta.env.DEV) return;
  callCounts[name] = (callCounts[name] ?? 0) + 1;
  if (typeof window !== "undefined") window.__deckCalls = callCounts;
};

/** The signed release Deck's channel offers instead of this build (M5). */
export type UpdateInfo = { version: string; older: boolean };

/**
 * Session archive ("cold storage"): every Claude session on this computer that
 * is not open in Herdr — scanned from Herdr's session snapshots and Claude's
 * transcripts, so nothing has to be archived first. Keyed by session ids.
 */
export interface ArchivedSession { tab_label: string; agent?: string | null; session_id?: string | null; cwd: string; resumable: boolean;
  /** The session's name in Claude; absent from a deck-server older than this Deck. */
  title?: string | null }
export interface ArchiveEntry {
  id: string;
  source: "herdr" | "claude";
  label: string;
  repo_name?: string | null;
  branch?: string | null;
  cwd: string;
  repo_root?: string | null;
  linked_worktree: boolean;
  sessions: ArchivedSession[];
  last_active_ms: number;
  prompt?: string | null;
  prompts: number;
  summary?: string | null;
  summary_state: "pending" | "ready" | "failed" | "none";
  summary_error?: string | null;
  status: "closed" | "restored";
  restored_at_ms?: number | null;
  restored_workspace_id?: string | null;
  /** The server whose archive it is in. */
  server?: string | null;
}

/** A user-made group of repositories in the ARCHIVE tree; repos in no group are in the main group. */
export interface RepoGroup { id: string; name: string; repos: string[]; hidden: boolean }

/** One Claude Code configuration file of a repository (HARNESS view). */
export interface HarnessItem { kind: string; name: string; path: string; size: number; mtime_ms: number; local: boolean; description?: string | null; tags: string[]; argument_hint?: string | null }
export interface HarnessRepo { key: string; name: string; root: string; personal: boolean; exists: boolean; items: HarnessItem[] }

/** A background job on a server's machine (clone, transfer): `deck.*.status`. */
export interface MachineJob {
  job?: string;
  state?: "running" | "done" | "failed" | "cancelled";
  phase?: string;
  percent?: number | null;
  message?: string | null;
  path?: string | null;
  [key: string]: unknown;
}

/** A harness entry pinned to the QUICKHACKS panel. */
/** `server`: the server whose harness it was pinned from (none: one on this computer, pinned before servers). */
export interface Hack { id: string; name: string; kind: string; source: "personal" | "project"; repo_key?: string | null; repo_name?: string | null; path: string; description?: string | null; argument_hint?: string | null; server?: string | null;
  /** `quickhack.<name>` (src/theme/quickhackIcons.ts); absent or unknown shows the default one. */
  icon?: string | null }
export interface HacksSaved { hacks: Hack[]; collapsed: boolean }
export interface WorktreeInfo { path: string; branch?: string | null; is_bare: boolean; is_detached: boolean; is_prunable: boolean; is_linked_worktree: boolean; open_workspace_id?: string | null; label: string }
export interface QuickhackEvent { run: string; stage: "workspace" | "shell" | "agent" | "prompt" | "done" | "error"; detail: unknown }

/** UPLINK: git state of a checkout and what a pull brought in. */
export interface GitSync { branch?: string | null; upstream?: string | null; behind: number; ahead: number; dirty: boolean }
export interface UplinkCommit { sha: string; title: string; pr?: number | null; url?: string | null; author: string; at_ms: number }
export interface Update { id: string; repo: string; path: string; branch: string; from: string; to: string; at_ms: number; commits: UplinkCommit[]; seen: boolean; server?: string | null }

/** A line-aligned slice of a Claude Code transcript (`~/.claude/projects/…/<session>.jsonl`). */
export interface TranscriptChunk {
  session_id: string; path: string; start: number; end: number; len: number;
  /** There are more lines in the direction asked for: read on from there. */
  more?: boolean;
  /** The file is another one than that of the offset asked with: nothing shown before belongs to it. */
  reset?: boolean;
  /** Deck's own copy, the server was not asked: read on from `end` for what was written since. */
  stale?: boolean;
  /** JSON each; what was too long for a page is `{"deck_elided": …}` (src/elided.ts). */
  lines: string[];
}

/** Server of a tagged id; `null` lets the Rust side pick the primary server. */
const srv = (server?: string | null) => (server ? server : null);

/** Quickhack runs → the server they were launched on, to tag their progress events. */
const runServer = new Map<string, string | null>();

export const api = {
  ping: (server?: string | null) => invoke<{ version: string; protocol: number }>("herdr_ping", { server: srv(server) }),
  /**
   * The trees of the servers that have to be asked for them (stock Herdr, older
   * deck-servers), ids tagged `<server>|<id>` (see `servers.ts`); why one did not answer is in `down`.
   */
  tree: async (servers: string[]): Promise<Trees> => {
    count("herdr_tree");
    const results = await Promise.allSettled(servers.map((server) => invoke<Tree>("herdr_tree", { server })));
    const trees: Record<string, Tree> = {};
    const down: Record<string, string> = {};
    results.forEach((r, i) => { if (r.status === "fulfilled") trees[servers[i]] = tagTree(servers[i], r.value); else down[servers[i]] = String(r.reason); });
    return { trees, down };
  },
  paneRead: (paneKey: string, lines = 400) => {
    count("herdr_pane_read");
    const { server, id } = splitId(paneKey);
    return invoke<{ read: PaneRead }>("herdr_pane_read", { server: srv(server), paneId: id, lines });
  },
  sendText: (paneKey: string, text: string) => { const { server, id } = splitId(paneKey); return invoke("herdr_pane_send_text", { server: srv(server), paneId: id, text }); },
  sendKeys: (paneKey: string, keys: string[]) => { const { server, id } = splitId(paneKey); return invoke("herdr_pane_send_keys", { server: srv(server), paneId: id, keys }); },
  /**
   * What a headless Claude session (docs/adr/0003-headless-claude.md) must not be told twice:
   * `send {text, images?}`, `respond {request_id, response}`, `interrupt`, `set {model?, permission_mode?}`…
   * Rejects with `NotConfirmed` when the link broke before the answer; any other error: it was not done.
   */
  command: async (paneKey: string, method: "send" | "respond" | "interrupt" | "set" | "resume" | "rewind" | "restart", params: Record<string, unknown> = {}): Promise<unknown> => {
    const { server, id } = splitId(paneKey);
    // Whose words they are, for the usage report; an older server does not look at it.
    const said = method === "send" || method === "rewind" ? { ...params, origin: "desktop" } : params;
    const r = await invoke<Outcome>("node_command", { server: srv(server), paneId: id, method, params: said });
    if (r.state === "ok") return r.result;
    throw r.state === "not_confirmed" ? new NotConfirmed(r.error) : new Error(r.error);
  },
  agentCall: (paneKey: string, method: "attach" | "main", params: Record<string, unknown> = {}) => {
    const { server, id } = splitId(paneKey);
    return invoke<unknown>("agent_call", { server: srv(server), method, params: { ...params, pane_id: id } });
  },
  /** The nodes' state (src/nodeStore.ts): whole, then `onNode`; each event is confirmed with `nodeAck`. */
  nodeState: () => invoke<NodeWhole[]>("node_state"),
  nodeAck: (server: string, n: number) => invoke<void>("node_ack", { server, n }),
  nodeTold: (server: string, items: Told[]) => invoke<void>("node_told", { server, items }),
  nodeDir: (server: string, hash: string) => invoke<Directory>("node_dir", { server, hash }),
  /** The input of a request that came without it; the chat's record brings it. */
  nodeAsk: (paneKey: string, requestId: string) => { const { server, id } = splitId(paneKey); return invoke<unknown>("node_ask", { server: srv(server), paneId: id, requestId }); },
  /** What became of a message the server took (src/confirm.ts); null: it is of an older build and cannot say. */
  nodeFate: (paneKey: string, uuid: string) => { const { server, id } = splitId(paneKey); return invoke<Fate | null>("node_fate", { server: srv(server), paneId: id, uuid }); },
  onNode: (cb: (e: NodeEvent) => void): Promise<UnlistenFn> => listen<NodeEvent>("deck://node", (e) => cb(e.payload)),
  /** The stream of the chat on screen: opening one ends the one before. Its events carry the number this returns. */
  chatOpen: (paneKey: string) => { const { server, id } = splitId(paneKey); return invoke<number>("chat_open", { server: srv(server), paneId: id }); },
  chatClose: (gen: number) => invoke<void>("chat_close", { gen }),
  chatAck: (gen: number, n: number) => invoke<void>("chat_ack", { gen, n }),
  onChat: (cb: (e: ChatEvent) => void): Promise<UnlistenFn> => listen<ChatEvent>("deck://chat", (e) => cb(e.payload)),
  /** Both connections to each machine. */
  lanes: () => invoke<LaneInfo[]>("lanes_get"),
  /**
   * Worker reports (ADR 0012), asked of the server of the chat they stand in, by event id.
   * With them comes what the conversation `session` handed on (type `handed`; an older server says nothing of it).
   * The pane ids that come back are tagged. `reply` answers one, `runClose` / `runRestore` act on its run.
   */
  reports: async (chatKey: string, events: string[], session: string): Promise<Reports> => {
    const { server } = splitId(chatKey);
    const r = await invoke<{ reports: Reports }>("agent_call", { server: srv(server), method: "reports", params: { events, owner_session: session } });
    return Object.fromEntries(Object.entries(r.reports ?? {}).map(([k, v]) => [k, { ...v, pane_id: v.pane_id && server ? tagId(server, v.pane_id) : v.pane_id }]));
  },
  reportReply: (chatKey: string, params: { event: string; text: string; images: unknown[]; quote?: string; reply_id: string }) =>
    invoke<{ queued?: boolean; repeated?: boolean }>("agent_call", { server: srv(splitId(chatKey).server), method: "reply", params: { ...params, origin: "desktop" } }),
  /** `working`: nothing was closed yet; ask the user, then call again with `stop`. */
  runClose: (chatKey: string, event: string, stop = false) =>
    invoke<{ state: "closed" | "working"; title?: string }>("agent_call", { server: srv(splitId(chatKey).server), method: "run_close", params: { event, stop } }),
  runRestore: (chatKey: string, event: string) => {
    const { server, id } = splitId(chatKey);
    return invoke<{ pane_id: string; existing: boolean; starting?: boolean }>("agent_call", { server: srv(server), method: "run_restore", params: { event, owner: id } });
  },
  focus: (target: "workspace" | "tab" | "pane", key: string) => { const { server, id } = splitId(key); return invoke("herdr_focus", { server: srv(server), target, id }); },
  /**
   * Tree actions (M3); the Rust side maps the name to a Herdr method with a fixed param set.
   * The server is the id's; an action without an id (a new space) names it in `server`.
   * Returned ids are tagged.
   */
  action: async (action: TreeAction, key?: string | null, options?: ActionOptions, server?: string | null) => {
    const parts = key ? splitId(key) : { server: server ?? "", id: null };
    const s = parts.server || server || null;
    const r = await invoke<unknown>("herdr_action", { server: srv(s), action, id: parts.id ?? null, options: options ?? null });
    return s ? tagDeep(s, r) : r;
  },
  /** SERVERS (preferences): what is connected, what discovery found. */
  servers: () => invoke<ServersView>("servers_list"),
  serversScan: () => invoke<ServersView>("servers_scan"),
  serversSeen: () => invoke<ServersView>("servers_seen"),
  serverConnect: (id: string) => invoke<ServersView>("server_connect", { id }),
  serverDisconnect: (id: string) => invoke<ServersView>("server_disconnect", { id }),
  serverStop: (id: string) => invoke<ServersView>("server_stop", { id }),
  serverRename: (id: string, name: string) => invoke<ServersView>("server_rename", { id, name }),
  serverAdd: (address: string) => invoke<ServersView>("server_add", { address }),
  serverForget: (id: string) => invoke<ServersView>("server_forget", { id }),
  /** CHECK in the ADD dialog: the servers on that machine that answer through its bridge. */
  serverProbe: (user: string, host: string, port: number) => invoke<Probed[]>("server_probe", { user, host, port }),
  /** Save the machine and connect the servers at `sockets` on it. */
  serverAddHost: (user: string, host: string, port: number, sockets: string[]) => invoke<ServersView>("server_add_host", { user, host, port, sockets }),
  /** Drop a machine (`user@host[:port]`) and all its servers; its bridge closes. */
  serverRemoveHost: (machine: string) => invoke<ServersView>("server_remove_host", { machine }),
  onServers: (cb: () => void): Promise<UnlistenFn> => listen("deck://servers", () => cb()),
  /** Clipboard text for ctrl+v / shift+insert; empty when the clipboard holds no text. */
  clipboardReadText: () => invoke<string>("clipboard_read_text"),
  /** The pane selection for ctrl+c / ctrl+insert / the pane menu's COPY. */
  clipboardWriteText: (text: string) => invoke<void>("clipboard_write_text", { text }),
  /** One line into `<app log dir>/deck-diag.log` (pane view consistency check). */
  diagLog: (line: string) => invoke<void>("diag_log", { line }),
  /** OS notification (M4); used when an agent starts waiting while its pane is not on screen. */
  notify: (title: string, body: string) => invoke<void>("notify", { title, body }),
  /** Updater (M5): `null` when up to date; errors (offline, no release yet) are advisory. */
  updateCheck: (preview: boolean) => invoke<UpdateInfo | null>("update_check", { preview }),
  updateInstall: (version: string) => invoke<void>("update_install", { version }),
  /** The archive of `server`'s machine (`deck.archive.*`), entries tagged with that server. */
  archiveList: (server: string) => invoke<ArchiveEntry[]>("archive_list", { server: srv(server) }),
  archiveClose: (workspaceKey: string, closeGroup = false) => { const { server, id } = splitId(workspaceKey); return invoke<{ id: string | null }>("archive_close", { server: srv(server), workspaceId: id, closeGroup }); },
  /** Reopen an entry of `server`'s archive on that server; the returned workspace id is tagged. */
  archiveRestore: async (id: string, server?: string | null) => {
    const r = await invoke<{ workspace_id: string; resumed: number }>("archive_restore", { id, server: srv(server) });
    return server ? tagDeep(server, r) : r;
  },
  archiveDelete: (id: string, server: string, removeWorktree = false) => invoke<{ removed_worktree: string | null }>("archive_delete", { id, server: srv(server), removeWorktree }),
  archiveSummarize: (id: string, server: string) => invoke<void>("archive_summarize", { id, server: srv(server) }),
  archiveGroupsGet: () => invoke<RepoGroup[]>("archive_groups_get"),
  archiveGroupsSet: (groups: RepoGroup[]) => invoke<RepoGroup[]>("archive_groups_set", { groups }),
  onArchive: (cb: () => void): Promise<UnlistenFn> => listen("deck://archive", () => cb()),
  /** http(s) links from chat/harness markdown open in the system browser, never in the webview. */
  openExternal: (url: string) => invoke<void>("open_external", { url }),
  /** Git work runs on `server`'s machine, where its checkouts are (`deck.uplink.*`). */
  uplinkSync: (server: string, paths: string[]) => invoke<Record<string, GitSync>>("uplink_sync", { server: srv(server), paths }),
  uplinkFetch: (server: string, roots: string[]) => invoke<Record<string, string>>("uplink_fetch", { server: srv(server), roots }),
  uplinkPull: (server: string, repo: string, path: string) => invoke<Update>("uplink_pull", { server: srv(server), repo, path }),
  /** Log pulls that ran outside Deck, found in the checkouts' reflogs; resolves to 1 when something was added. */
  uplinkScan: (server: string, items: { repo: string; path: string }[]) => invoke<number>("uplink_scan", { server: srv(server), items }),
  uplinkList: () => invoke<{ updates: Update[] }>("uplink_list"),
  uplinkSeen: () => invoke<{ updates: Update[] }>("uplink_seen"),
  uplinkRemove: (id: string) => invoke<{ updates: Update[] }>("uplink_remove", { id }),
  onUplink: (cb: () => void): Promise<UnlistenFn> => listen("deck://uplink", () => cb()),
  /** Sidebar "+": open a repository folder as a workspace; a new linked worktree in a repository. */
  repoOpen: async (path: string, label: string | undefined, server: string) =>
    tagDeep(server, await invoke<{ workspace_id: string; pane_id: string }>("repo_open", { server, path, label: label ?? null })),
  worktreeCreate: async (cwd: string, branch: string, base: string | undefined, server: string) =>
    tagDeep(server, await invoke<{ workspace_id: string; pane_id: string; path?: string | null }>("worktree_create", { server, cwd, branch, base: base ?? null })),
  quickhacksGet: () => invoke<HacksSaved>("quickhacks_get"),
  quickhacksSet: (saved: HacksSaved) => invoke<HacksSaved>("quickhacks_set", { saved }),
  /** `worktree.list` of the repository containing `cwd`. */
  quickhackWorktrees: async (cwd: string, server?: string | null) => {
    const r = await invoke<{ worktrees: WorktreeInfo[]; source?: { repo_root?: string } }>("quickhack_worktrees", { server: srv(server), cwd });
    return server ? tagDeep(server, r) : r;
  },
  /** Open a session in `cwd`, start `agent`, send `prompt`; progress on `deck://quickhack` keyed by `run`. */
  quickhackLaunch: async (run: string, launch: { cwd: string; repo_root: string; label?: string; agent: string; prompt: string }, server?: string | null) => {
    runServer.set(run, srv(server));
    const r = await invoke<{ workspace_id: string; pane_id: string }>("quickhack_launch", { server: srv(server), run, launch });
    return server ? tagDeep(server, r) : r;
  },
  onQuickhack: (cb: (e: QuickhackEvent) => void): Promise<UnlistenFn> =>
    listen<QuickhackEvent>("deck://quickhack", (e) => { const s = runServer.get(e.payload.run); cb(s ? tagDeep(s, e.payload) : e.payload); }),
  /** Personal (`~/.claude`) first, then the given repositories' Claude Code files, on `server`'s machine. */
  harnessScan: (server: string, repos: { key: string; name: string; root: string }[]) => invoke<HarnessRepo[]>("harness_scan", { server: srv(server), repos }),
  harnessRead: (server: string, path: string) => invoke<string>("harness_read", { server: srv(server), path }),
  /** Tag the untagged items of one repo (shadow claude -p → `tags:` in each file); false when already running. This computer's servers only. */
  harnessClassify: (server: string, key: string, items: HarnessItem[]) => invoke<boolean>("harness_classify", { server: srv(server), key, items }),
  onHarness: (cb: (e: { key: string; written?: number; error?: string }) => void): Promise<UnlistenFn> =>
    listen<{ key: string; written?: number; error?: string }>("deck://harness", (e) => cb(e.payload)),
  /** `from`: continue after this byte offset; `tail`: only the last N bytes (initial load). */
  transcriptRead: (sessionId: string, from?: number, tail?: number, server?: string | null) =>
    invoke<TranscriptChunk>("transcript_read", { server: srv(server), sessionId, from: from ?? null, tail: tail ?? null }),
  /** Whole transcript lines that end at byte `before`: one page, or up to `max` bytes of what Deck has already (`start` 0 = the beginning). */
  transcriptReadBefore: (sessionId: string, before: number, max: number, server?: string | null) =>
    invoke<TranscriptChunk>("transcript_read_before", { server: srv(server), sessionId, before, max }),
  /** The string (or line) a page left out: whole; of a line its raw JSON. */
  transcriptPart: (sessionId: string, e: { offset: number; bytes: number }, server?: string | null) =>
    invoke<string>("transcript_part", { server: srv(server), sessionId, offset: e.offset, bytes: e.bytes }),
  /** Transcript modified time (ms) per session id; sessions without a transcript are absent. */
  transcriptMtimes: (sessionIds: string[], server?: string | null) => invoke<Record<string, number>>("transcript_mtimes", { server: srv(server), sessionIds }),
  /** Tell the poller which transcript to watch for growth (`null` = none). */
  transcriptWatch: (sessionId: string | null, server?: string | null) => invoke<void>("transcript_watch", { server: srv(server), sessionId }),
  onTranscript: (cb: (e: { session_id: string; len: number }) => void): Promise<UnlistenFn> =>
    listen<{ session_id: string; len: number }>("deck://transcript", (e) => cb(e.payload)),
  /** What is at `path` on `server`'s machine (`~` expanded there). */
  folderState: (server: string | null, path: string) => invoke<{ path: string; exists: boolean; dir: boolean }>("fs_call", { server: srv(server), method: "stat", path }),
  /** Create the folder (with parents) on `server`'s machine. */
  folderCreate: (server: string | null, path: string) => invoke<{ path: string; exists: boolean; dir: boolean }>("fs_call", { server: srv(server), method: "mkdir", path }),
  /** Folders Claude Code knows on `server`'s machine (deck-server's `deck.repos.list`). */
  reposList: (server: string | null) => invoke<{ folders: { name: string; root: string; git: boolean }[] }>("repos_list", { server: srv(server) }),
  /** Work on `server`'s machine: `deck.git.clone.*`, `deck.github.*`, `deck.transfer.*` (the server does it on its own disk). */
  machine: <T = MachineJob>(server: string | null, method: string, params: Record<string, unknown> = {}) =>
    invoke<T>("machine_call", { server: srv(server), method, params }),
  /** Relay a transfer's pack from the source server's export to the target server's import (Deck only passes bytes). */
  transferRelay: (from: string | null, to: string | null, exportJob: string, importJob: string) =>
    invoke<{ relay: string }>("transfer_relay", { from: srv(from), to: srv(to), exportJob, importJob }),
  transferRelayStatus: (relay: string) => invoke<{ sent: number; size: number; done: boolean; error?: string | null }>("transfer_relay_status", { relay }),
  /** Open what arrived on `server` as spaces and resume its sessions there. */
  transferOpen: (server: string | null, worktrees: { path: string; root: boolean }[], sessions: { id: string; cwd: string }[]) =>
    invoke<{ resumed: number }>("transfer_open", { server: srv(server), worktrees, sessions }),
  /** The accounts of `server`'s machine (deck-server keeps them; Deck only asks). */
  accountsList: (server: string | null) => { count("accounts_call"); return invoke<AccountList>("accounts_call", { server: srv(server), method: "list", params: {} }); },
  accountsSwitch: (server: string | null, number: number) => invoke<AccountList>("accounts_call", { server: srv(server), method: "switch", params: { number } }),
  accountsRemove: (server: string | null, number: number) => invoke<AccountList>("accounts_call", { server: srv(server), method: "remove", params: { number } }),
  /** AUTO-SWITCH settings of `server`'s machine (the server switches by itself, ADR 0007). */
  autoSwitchGet: (server: string | null) => invoke<AutoSwitch>("accounts_call", { server: srv(server), method: "autoswitch.get", params: {} }),
  autoSwitchSet: (server: string | null, s: Partial<AutoSwitch>) =>
    invoke<AutoSwitch>("accounts_call", { server: srv(server), method: "autoswitch.set", params: { enabled: s.enabled, order: s.order, excluded: s.excluded } }),
  /** Starts Claude's sign-in on the server: the link to open and the id `accountsLoginFinish` needs. */
  accountsLoginStart: (server: string | null) => invoke<{ login_id: string; url: string }>("accounts_call", { server: srv(server), method: "login.start", params: {} }),
  accountsLoginFinish: (server: string | null, loginId: string, code: string, activate = false) =>
    invoke<AccountList>("accounts_call", { server: srv(server), method: "login.finish", params: { login_id: loginId, code, activate } }),
  // The payload is whatever Herdr sent plus `server`; its ids are tagged here
  // and `routeEvent` validates the shape.
  onEvent: (cb: (event: HerdrEvent, server: string | null) => void): Promise<UnlistenFn> =>
    listen<HerdrEvent>("herdr://event", (e) => {
      const server = typeof e.payload?.server === "string" ? e.payload.server : null;
      cb(server ? tagDeep(server, e.payload) : e.payload, server);
    }),
  onOffline: (cb: (server: string | null, message: string) => void): Promise<UnlistenFn> =>
    listen<{ server?: string; error?: string } | string>("herdr://offline", (e) =>
      typeof e.payload === "string" ? cb(null, e.payload) : cb(e.payload.server ?? null, e.payload.error ?? "offline")),
};

export function accountLabel(a: Account): string {
  const alias = (accountName(a.email) ?? a.alias ?? "").trim();
  if (alias) return alias.toUpperCase();
  const [user, domain = ""] = a.email.split("@");
  const org = domain.split(".")[0];
  return (/gmail|proton|outlook|hotmail|yahoo/i.test(org) ? user : org).toUpperCase();
}

export function usageOf(a: Account) {
  const u = a.usage ?? a.lastGoodUsage ?? {};
  const pct = (x?: number) => (typeof x === "number" && isFinite(x) ? Math.max(0, Math.min(100, Math.round(x))) : null);
  return {
    five: pct(u.fiveHour?.pct), fiveReset: u.fiveHour?.countdown,
    week: pct(u.sevenDay?.pct), weekReset: u.sevenDay?.countdown,
    scoped: (u.scoped ?? []).map((s) => ({ name: s.name, pct: pct(s.pct), reset: s.countdown })),
  };
}

export type Zone = "safe" | "public" | "restricted" | "danger";
export function zoneOf(a?: Account): Zone {
  if (!a) return "danger";
  if (a.usageStatus && /relogin|expired|error/i.test(a.usageStatus)) return "danger";
  const { five, week } = usageOf(a);
  const worst = Math.max(five ?? 0, week ?? 0);
  if (worst >= 100) return "danger";
  if (worst >= 80) return "restricted";
  if (worst >= 50) return "public";
  return "safe";
}
