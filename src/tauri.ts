/**
 * The Tauri bridge, with a browser fallback. Inside the Tauri window these are
 * the real `invoke` / `listen` / window handle. Opened as a plain page (the
 * Vite dev server in a browser, `npm run dev`), Tauri is absent, so a small
 * in-memory stand-in answers the same commands with synthetic data: enough to
 * look at and drive the UI (menus, palette, rendering) without Herdr. The
 * stand-in never ships behaviour of its own — every command maps to what
 * the Rust side would answer. It is there in development only: a production
 * build leaves it and its data out, and answers nothing outside Tauri.
 */
import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { listen as tauriListen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow as tauriWindow } from "@tauri-apps/api/window";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { chatScene } from "./standin-chat";
import { runsScene } from "./standin-runs";
import { reportsScene } from "./standin-reports";
import { constructsScene } from "./standin-constructs";
import { historyScene, nodesScene, type NodeScene } from "./standin-nodes";
import { telemetryNodes, telemetryScene } from "./standin-telemetry";
import { healthScene } from "./standin-health";
import { isOrch, orchScene } from "./standin-orch";
import { uplinkScene } from "./standin-uplink";
import { loadoutGroups, loadoutScene } from "./standin-loadout";
import { archiveGroups, archiveScene } from "./standin-archive";

// Repo groups of the browser stand-in, kept for the page's lifetime.
let standGroups: { id: string; name: string; repos: string[]; hidden: boolean }[] = [
  { id: "gp", name: "Personal", repos: ["elsewhere"], hidden: true },
  { id: "gt", name: "Tools", repos: ["atlas", "netrunner-deck"], hidden: false },
];

export const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export const invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T> =
  inTauri || !import.meta.env.DEV ? tauriInvoke : (cmd, args) => fake.invoke(cmd, args ?? {}) as Promise<any>;

export const listen: <T>(event: string, cb: (e: { payload: T }) => void) => Promise<UnlistenFn> =
  inTauri || !import.meta.env.DEV ? tauriListen : (event, cb) => fake.listen(event, cb as (e: { payload: unknown }) => void);

export const getCurrentWindow = inTauri
  ? tauriWindow
  : () => ({ minimize: async () => {}, toggleMaximize: async () => {}, close: async () => { window.close(); } });

/**
 * The native window's and the webview's background (what shows before the page
 * paints and while the window is resized). Needs `core:window:allow-set-background-color`
 * and `core:webview:allow-set-webview-background-color` (src-tauri/capabilities).
 * In a browser there is no native window: nothing to do.
 */
export const setWindowBackground: (rgb: [number, number, number]) => Promise<void> = inTauri
  ? (rgb) => getCurrentWebviewWindow().setBackgroundColor([...rgb, 255])
  : async () => {};

// ---------------------------------------------------------------------------
// Browser stand-in. Deterministic, mutable through the same actions the UI
// offers, with a pane that keeps "typing" so incremental rendering is visible.
// ---------------------------------------------------------------------------
type Listener = (e: { payload: unknown }) => void;

const fake = !import.meta.env.DEV ? undefined as never : (() => {
  const listeners = new Map<string, Set<Listener>>();
  const emit = (event: string, payload: unknown) => {
    const e = payload as { server?: string; event?: string } | null;
    // The layout of a deck-server changed: its node says how.
    if (event === "herdr://event" && e?.event === "layout_updated" && e.server) nodeScene.changed(e.server);
    listeners.get(event)?.forEach((l) => l({ payload }));
  };

  let n = 0;
  const id = (p: string) => `${p}${++n}`;
  const workspaces = [
    { workspace_id: "w1", number: 1, label: "Atlas", focused: true, pane_count: 4, tab_count: 3, active_tab_id: "w1:t1", agent_status: "working", worktree: { repo_key: "atlas", repo_name: "Atlas", is_linked_worktree: false } },
    { workspace_id: "w2", number: 2, label: "Infra", focused: false, pane_count: 1, tab_count: 1, active_tab_id: "w2:t1", agent_status: "blocked" },
    { workspace_id: "w3", number: 3, label: "search-v2", focused: false, pane_count: 1, tab_count: 1, active_tab_id: "w3:t1", agent_status: "idle", worktree: { repo_key: "atlas", repo_name: "Atlas", branch: "search-v2", is_linked_worktree: true } },
  ];
  const tabs = [
    { tab_id: "w1:t1", workspace_id: "w1", number: 1, label: "main", focused: true, pane_count: 1, agent_status: "working" },
    { tab_id: "w1:t2", workspace_id: "w1", number: 2, label: "tests", focused: false, pane_count: 1, agent_status: "blocked" },
    { tab_id: "w1:t3", workspace_id: "w1", number: 3, label: "review", focused: false, pane_count: 2, agent_status: "idle" },
    { tab_id: "w2:t1", workspace_id: "w2", number: 1, label: "ops", focused: true, pane_count: 1, agent_status: "blocked" },
    { tab_id: "w3:t1", workspace_id: "w3", number: 1, label: "1", focused: true, pane_count: 1, agent_status: "idle" },
  ];
  const panes = [
    { pane_id: "w1:p1", terminal_id: "t1", workspace_id: "w1", tab_id: "w1:t1", focused: true, cwd: "C:\\Workspace\\Atlas", agent: "claude", display_agent: "Claude", title: "claude", agent_status: "working", tokens: { ctx: "42" } },
    { pane_id: "w1:p2", terminal_id: "t2", workspace_id: "w1", tab_id: "w1:t2", focused: false, cwd: "C:\\Workspace\\Atlas", agent: "claude", agent_status: "blocked", tokens: { ctx: "71" } },
    { pane_id: "w1:p3", terminal_id: "t5", workspace_id: "w1", tab_id: "w1:t3", focused: false, cwd: "C:\\Workspace\\Atlas", agent: "codex", display_agent: "Codex", title: "codex", agent_status: "idle", tokens: { ctx: "9" } },
    { pane_id: "w1:p4", terminal_id: "t6", workspace_id: "w1", tab_id: "w1:t3", focused: false, cwd: "C:\\Workspace\\Atlas", agent: null, title: "pwsh", agent_status: "unknown" },
    { pane_id: "w2:p1", terminal_id: "t3", workspace_id: "w2", tab_id: "w2:t1", focused: true, cwd: "C:\\Workspace\\Infra", agent: "claude", agent_status: "blocked" },
    { pane_id: "w3:p1", terminal_id: "t4", workspace_id: "w3", tab_id: "w3:t1", focused: true, cwd: "C:\\Workspace\\Atlas-search", agent: null, title: "pwsh", agent_status: "unknown" },
  ];
  const agents = () => panes.filter((p) => p.agent).map((p) => ({ terminal_id: p.terminal_id, agent: p.agent, display_agent: p.display_agent, agent_status: p.agent_status, tokens: p.tokens, workspace_id: p.workspace_id, tab_id: p.tab_id, pane_id: p.pane_id, focused: p.focused }));
  const noLogin = new URLSearchParams(location.search).has("signin");
  const accounts: { activeAccountNumber: number | null; accounts: { number: number; email: string; alias?: string; active: boolean; usageStatus?: string; usage?: Record<string, unknown> }[] } = noLogin
    ? { activeAccountNumber: null, accounts: [] }
    : {
      activeAccountNumber: 1,
      accounts: [
        { number: 1, email: "one@example.com", alias: "MAIN", active: true, usage: { fiveHour: { pct: 7, countdown: "14m" }, sevenDay: { pct: 4, countdown: "6d 5h" } } },
        { number: 2, email: "two@example.com", alias: "SPARE", active: false, usage: { fiveHour: { pct: 4 }, sevenDay: { pct: 24 } } },
      ],
    };
  // ?hotquota: the second identity near its limits (yellow and red bars, which glitch), for
  // scripts/visual/behaviour.mjs; the captures never set it.
  // ?hotquota=none: it has no figure for one window.
  const hot = new URLSearchParams(location.search).get("hotquota");
  if (hot !== null && accounts.accounts[1]) accounts.accounts[1].usage = hot === "none" ? { sevenDay: { pct: 24 } } : { fiveHour: { pct: 93 }, sevenDay: { pct: 76 } };

  // A Claude Code-like transcript that grows a line every few seconds.
  const DIM = "\x1b[2m", RST = "\x1b[0m", BAND = "\x1b[48;2;40;40;40m";
  const base = [
    `${BAND}❯ check the project state${RST}`,
    "",
    "● I'll look at the roadmap and the open items.",
    "",
    "● Read(docs/plan/ROADMAP.md)",
    `  ⎿  ${DIM}Read 230 lines${RST}`,
    "",
    "● M1 is closed; M2 is the next milestone.",
  ];
  const extra = ["  The pane view polls pane.read today.", "  Streaming is planned through the fork.", "  Scroll position should survive updates.", "", "● Done."];
  let grown = 0;
  let revision = 2;
  const transcript = () => {
    const body = [...base, ...extra.slice(0, grown)];
    const box = ["─".repeat(80), `❯ ${"typed".slice(0, grown % 6)}`, "─".repeat(80), `  ${DIM}? for shortcuts${RST}`];
    const lines = [...body, "", ...box];
    const promptIdx = lines.length - 3;
    return { text: lines.join("\n"), revision, cursor: { line: promptIdx, col: 2 + ("typed".slice(0, grown % 6)).length, visible: true, shape: 0 } };
  };
  setInterval(() => {
    if (grown < extra.length) { grown++; revision += 2; emit("herdr://event", { ...(legacy ? {} : { server: "herdr" }), event: "pane_output_changed", data: { type: "pane_output_changed", pane_id: "w1:p1", workspace_id: "w1", revision } }); }
  }, 3000);

  (window as any).__deckEmit = emit;
  const tree = () => ({ workspaces, tabs, panes, agents: agents() });

  // Servers: the user's Herdr and a trial deck-server are connected, a dev
  // session is found but not connected. The second server reuses the same
  // local ids (`w1:p1`), as real servers do. `?servers=0` starts with none
  // connected (the first-run list), `?servers=down` takes deck-server offline.
  const q = new URLSearchParams(location.search);
  // `?servers=legacy`: a Rust side from before SERVERS (no servers_* commands, no `server` on events).
  const legacy = q.get("servers") === "legacy";
  type FakeServer = { id: string; name: string; kind: "herdr" | "deck-server"; address: string; connected: boolean; manual: boolean; found: boolean; new: boolean; remote?: boolean; machine?: string | null; status: { state: string; version?: string; protocol?: number; error?: string } };
  const online = { state: "online", version: "0.9.5", protocol: 22 };
  const servers: FakeServer[] = [
    { id: "herdr", name: "herdr", kind: "herdr", address: "\\\\.\\pipe\\C:\\Users\\me\\AppData\\Roaming\\herdr\\herdr.sock", connected: q.get("servers") !== "0", manual: false, found: true, new: false, status: { ...online } },
    { id: "deck-server/try", name: "deck-server · try", kind: "deck-server", remote: q.get("remote") === "1", address: "\\\\.\\pipe\\C:\\Users\\me\\AppData\\Roaming\\deck-server\\sessions\\try\\herdr.sock", connected: q.get("servers") !== "0", manual: false, found: true, new: false,
      status: q.get("servers") === "down" ? { state: "offline", error: "herdr server is not reachable at \\\\.\\pipe\\…\\try\\herdr.sock: Access is denied. (os error 5) — Herdr runs elevated" } : { ...online } },
    { id: "herdr-dev/decktest", name: "herdr-dev · decktest", kind: "herdr", address: "\\\\.\\pipe\\C:\\Users\\me\\AppData\\Roaming\\herdr-dev\\sessions\\decktest\\herdr.sock", connected: false, manual: false, found: true, new: true, status: { ...online } },
    { id: "dev@build-box.example.com/deck-server", name: "deck-server @ dev@build-box.example.com", kind: "deck-server", address: "dev@build-box.example.com:/home/dev/.config/deck-server/herdr.sock", connected: q.get("xfer") === "1", manual: true, found: true, new: false, remote: true, machine: "dev@build-box.example.com", status: { state: "online", version: "0.4.0", protocol: 22 } },
  ];
  // `?names=long|equal`: SYNC's two machines are called almost, or wholly, the same (#250); with `xfer=1`.
  const alike = q.get("names");
  if (alike) { servers[1].name = alike === "equal" ? "build-node" : "production-cluster-europe-north-build-01"; servers[3].name = alike === "equal" ? "build-node" : "production-cluster-europe-north-release-02"; servers[0].connected = false; }
  // `?telemetry=nodes…`: the four nodes of the demo week (src/standin-telemetry.ts) in place of these.
  const usageKinds = q.get("telemetry") ?? "";
  const usage = telemetryScene(usageKinds);
  // `?health=cpu…`: System Health of these servers (src/standin-health.ts).
  const health = healthScene(q.get("health") ?? "ok");
  // `?orch=on`: a deck-server with the parts of ADR 0018 (src/standin-orch.ts); without it they are unknown.
  const pulls = uplinkScene(q.get("uplink"));
  const orchestrated = q.has("orch") ? orchScene(q.get("orch")!) : null;
  if (usageKinds) servers.splice(0, servers.length, ...telemetryNodes().map((n, i): FakeServer => ({
    ...n, kind: "deck-server", address: `${n.name}.sock`, connected: true, manual: false, found: true, new: false,
    status: usageKinds.split(",").includes("offline") && i === 2 ? { state: "offline", error: "no answer within 20s" } : { ...online },
  })));
  // Saved machines the last scan could not reach (`?servers=0` has none).
  const unreachable: { machine: string; error: string }[] = q.get("servers") === "0" ? [] : [{ machine: "dev@old-box.example.com:2222", error: "ssh dev@old-box.example.com:2222: no answer within 20s" }];
  const view = () => ({ servers: servers.filter((s) => s.connected || s.found || s.manual).map((s) => ({ ...s })), scanned: true, unreachable: unreachable.map((m) => ({ ...m })) });
  /** CHECK in the ADD dialog: a host with `down`, `nobridge`, `refused` or `empty` in its name fails that way. */
  const probe = (user: string, host: string, port: number) => {
    const key = `${user}@${host.includes(":") ? `[${host}]` : host}${port === 22 ? "" : `:${port}`}`;
    if (/down/.test(host)) throw new Error(`ssh ${key}: no answer within 20s`);
    if (/refused/.test(host)) throw new Error(`ssh ${key}: ${user}@${host}: Permission denied (publickey).`);
    if (/nobridge/.test(host)) throw new Error(`bridge on ${key}: no deck-server with a bridge there`);
    if (/empty/.test(host)) throw new Error(`no Herdr or deck-server is running on ${key}`);
    const home = `/home/${user}/.config`;
    return [
      { id: `${key}/herdr`, name: "herdr", kind: "herdr" as const, socket: `${home}/herdr/herdr.sock`, version: "0.9.5", protocol: 22, preferred: false },
      { id: `${key}/deck-server`, name: "deck-server", kind: "deck-server" as const, socket: `${home}/deck-server/herdr.sock`, version: "0.4.0", protocol: 22, preferred: true },
      { id: `${key}/deck-server/try`, name: "deck-server · try", kind: "deck-server" as const, socket: `${home}/deck-server/sessions/try/herdr.sock`, version: "0.4.0", protocol: 22, preferred: false },
    ].map((p) => ({ ...p, connected: !!servers.find((s) => s.id === p.id)?.connected, key }));
  };
  const changed = () => { nodeScene.sync(); setTimeout(() => emit("deck://servers", "changed"), 5); return view(); };
  const srv = (id: unknown) => { const s = servers.find((x) => x.id === id); if (!s) throw new Error(`unknown server ${String(id)}`); return s; };
  const trial = {
    workspaces: [{ workspace_id: "w1", number: 1, label: "scratch", focused: true, pane_count: 2, tab_count: 1, active_tab_id: "w1:t1", agent_status: "idle" }],
    tabs: [{ tab_id: "w1:t1", workspace_id: "w1", number: 1, label: "scratch", focused: true, pane_count: 2, agent_status: "idle" }],
    panes: [
      { pane_id: "w1:p1", terminal_id: "t1", workspace_id: "w1", tab_id: "w1:t1", focused: true, cwd: "C:\\Temp\\scratch", agent: null, title: "pwsh", agent_status: "unknown" },
      { pane_id: "w1:p2", terminal_id: "t2", workspace_id: "w1", tab_id: "w1:t1", focused: false, cwd: "C:\\Temp\\scratch", agent: "deck-claude", agent_status: "blocked" },
    ],
    agents: [{ terminal_id: "t2", agent: "deck-claude", agent_status: "blocked", workspace_id: "w1", tab_id: "w1:t1", pane_id: "w1:p2", focused: false }],
  };
  if (q.get("xfer") === "1") {
    trial.workspaces = [
      { workspace_id: "w1", number: 1, label: "atlas", focused: true, pane_count: 2, tab_count: 1, active_tab_id: "w1:t1", agent_status: "idle", worktree: { repo_key: "atlas", repo_name: "atlas", branch: "main", is_linked_worktree: false, checkout_path: "C:\\Temp\\atlas" } },
      { workspace_id: "w2", number: 2, label: "feat", focused: false, pane_count: 1, tab_count: 1, active_tab_id: "w2:t1", agent_status: "idle", worktree: { repo_key: "atlas", repo_name: "atlas", branch: "feat/clone", is_linked_worktree: true, checkout_path: "C:\\Temp\\atlas-feat" } },
    ] as never;
    trial.tabs.push({ tab_id: "w2:t1", workspace_id: "w2", number: 1, label: "feat chat", focused: false, pane_count: 1, agent_status: "idle" });
    trial.panes.push({ pane_id: "w2:p1", terminal_id: "t3", workspace_id: "w2", tab_id: "w2:t1", focused: false, cwd: "C:\\Temp\\atlas-feat", agent: "deck-claude", agent_status: "idle" });
  }
  // ?tabs=30 (#105): that many tabs with long names in the trial server's space; the tests change
  // the tree through `__deckTrial` and announce it with `layout_updated`.
  for (let n = 3; n <= Number(q.get("tabs") ?? 0) + 1; n++) {
    const agent_status = n % 7 === 0 ? "working" : "idle", at = { workspace_id: "w1", tab_id: `w1:t${n}`, focused: false };
    trial.tabs.push({ ...at, number: n, label: `long chat name ${n}${n % 5 ? "" : " that goes on and on and on"}`, pane_count: 1, agent_status });
    trial.panes.push({ ...at, pane_id: `w1:p${n}`, terminal_id: `t${n}`, cwd: "C:\\Temp\\scratch", agent: "deck-claude", agent_status });
    trial.agents.push({ ...at, pane_id: `w1:p${n}`, terminal_id: `t${n}`, agent: "deck-claude", agent_status });
  }
  if (q.has("tabs")) (window as any).__deckTrial = trial;
  // ?orchestra=1: the trial server knows orchestrators (ADR 0011): a MAIN
  // chat, its two workers and a worker of a worker that waits for the user.
  // ?orchestra=states (#103): the same with a worker in every other state too.
  const states = q.get("orchestra") === "states";
  if (q.get("orchestra") === "1" || states) {
    const chat = (n: number, label: string, status: string) => {
      trial.tabs.push({ tab_id: `w1:t${n}`, workspace_id: "w1", number: n, label, focused: false, pane_count: 1, agent_status: status });
      trial.panes.push({ pane_id: `w1:p${n}`, terminal_id: `t${n}`, workspace_id: "w1", tab_id: `w1:t${n}`, focused: false, cwd: "C:\\Temp\\scratch", agent: "deck-claude", agent_status: status });
      trial.agents.push({ terminal_id: `t${n}`, agent: "deck-claude", agent_status: status, workspace_id: "w1", tab_id: `w1:t${n}`, pane_id: `w1:p${n}`, focused: false });
    };
    chat(3, "lead", "idle"); chat(4, "api", "working"); chat(5, "ui", "idle"); chat(6, "probe", "blocked");
    (trial as { roles?: unknown[] }).roles = [
      { pane_id: "w1:p2", main: false }, { pane_id: "w1:p3", main: true },
      { pane_id: "w1:p4", main: false, started_by: "w1:p3" }, { pane_id: "w1:p5", main: false, started_by: "w1:p3" },
      { pane_id: "w1:p6", main: false, started_by: "w1:p4" },
    ];
    if (states) {
      chat(7, "tests", "idle"); chat(8, "docs", "done"); chat(9, "bench", "unknown");
      (trial as { roles?: unknown[] }).roles!.push({ pane_id: "w1:p7", main: false, started_by: "w1:p3", failed: true },
        { pane_id: "w1:p8", main: false, started_by: "w1:p3" }, { pane_id: "w1:p9", main: false, started_by: "w1:p3" });
    }
  }
  // ?orchestra=big (#50–#52): three MAIN chats with 124, 56 and 38 workers
  // over several levels, a few waiting or failed, and three standalone chats.
  if (q.get("orchestra") === "big") {
    const roles: { pane_id: string; main: boolean; started_by?: string | null; failed?: boolean }[] = [{ pane_id: "w1:p2", main: false }];
    const repos = ["Alpha", "Beta", "Gamma", "Delta", "Database", "Payments", "Search", "Billing"];
    const jobs = ["Hotfix", "Tests", "Review", "Build", "Migration", "Refactor", "Docs", "Bench"];
    let n = 3;
    const space = (label: string, repo: string, branch: string) => {
      const id = `w${trial.workspaces.length + 1}`;
      trial.workspaces.push({ workspace_id: id, number: trial.workspaces.length + 1, label, focused: false, pane_count: 0, tab_count: 0, active_tab_id: "", agent_status: "idle",
        worktree: { repo_key: repo.toLowerCase(), repo_name: repo, branch, is_linked_worktree: branch !== "main", checkout_path: `C:\\Work\\${repo}-${branch}` } } as never);
      return id;
    };
    const spaces = repos.map((r, i) => space(r, r, i % 2 ? `fix-${i}` : "main"));
    const chat = (label: string, status: string, ws: string) => {
      const id = `${ws}:p${n}`;
      trial.tabs.push({ tab_id: `${ws}:t${n}`, workspace_id: ws, number: n, label, focused: false, pane_count: 1, agent_status: status });
      trial.panes.push({ pane_id: id, terminal_id: `t${n}`, workspace_id: ws, tab_id: `${ws}:t${n}`, focused: false, cwd: `C:\\Work\\${label}`, agent: "deck-claude", agent_status: status });
      trial.agents.push({ terminal_id: `t${n}`, agent: "deck-claude", agent_status: status, workspace_id: ws, tab_id: `${ws}:t${n}`, pane_id: id, focused: false });
      n += 1;
      return id;
    };
    /** A MAIN with `run` working, `idle` idle, the listed problems, spread over three levels. */
    const main = (label: string, run: number, idle: number, problems: [number, "input" | "failed"][]) => {
      const lead = chat(label, "idle", "w1");
      roles.push({ pane_id: lead, main: true });
      const leads = [lead];
      const states: string[] = [...Array(run).fill("working"), ...Array(idle).fill("idle")];
      // Seeded shuffle: the same picture every run.
      for (let i = states.length - 1, x = 7; i > 0; i--) { x = (x * 48271) % 2147483647; const j = x % (i + 1); [states[i], states[j]] = [states[j], states[i]]; }
      states.forEach((st, i) => {
        const owner = i < 6 ? lead : leads[1 + ((i * 7) % Math.min(leads.length - 1, 12))] ?? lead;
        const id = chat(`${jobs[i % jobs.length]} ${i + 1}`, st, spaces[i % spaces.length]);
        roles.push({ pane_id: id, main: false, started_by: owner });
        if (i < 18) leads.push(id);
      });
      for (const [k, kind] of problems) {
        const id = chat(jobs[k], kind === "input" ? "blocked" : "idle", spaces[k]);
        roles.push({ pane_id: id, main: false, started_by: leads[1 + (k % (leads.length - 1))], failed: kind === "failed" });
      }
    };
    main("BUILD KEEPER", 87, 32, [[0, "input"], [1, "failed"], [2, "input"], [3, "failed"], [4, "input"]]);
    main("ATLAS", 32, 23, [[5, "input"]]);
    main("NETRUNNER", 12, 26, []);
    for (const [label, st] of [["CLEANUP", "idle"], ["REFACTORING", "working"], ["SCRATCH", "idle"]] as const) roles.push({ pane_id: chat(label, st, "w1"), main: false });
    (trial as { roles?: unknown[] }).roles = roles;
  }
  // ?orchestra=runs: a working day's RUNS (src/standin-runs.ts).
  if (q.get("orchestra") === "runs") runsScene(trial, q.has("gone"));
  // ?orchestra=reports (#58, #59, #63): a MAIN chat with its runs' reports (src/standin-reports.ts).
  const addChat = (n: number, label: string, status: string) => {
    trial.tabs.push({ tab_id: `w1:t${n}`, workspace_id: "w1", number: n, label, focused: false, pane_count: 1, agent_status: status });
    trial.panes.push({ pane_id: `w1:p${n}`, terminal_id: `t${n}`, workspace_id: "w1", tab_id: `w1:t${n}`, focused: false, cwd: "C:\\Temp\\scratch", agent: "deck-claude", agent_status: status });
    trial.agents.push({ terminal_id: `t${n}`, agent: "deck-claude", agent_status: status, workspace_id: "w1", tab_id: `w1:t${n}`, pane_id: `w1:p${n}`, focused: false });
  };
  // ?chat=talk|feed,hold…: a conversation with every kind of message and step (src/standin-chat.ts).
  const talkScene = q.has("chat") ? chatScene(q.get("chat")!.split(","), trial, addChat) : null;
  const scene = q.get("orchestra") === "reports" ? reportsScene(trial, addChat, emit) : talkScene;
  const loadScene = q.has("loadout") ? loadoutScene(q.get("loadout")!.split(",")) : null;
  if (loadScene) standGroups = loadoutGroups;
  const botScene = q.has("constructs") ? constructsScene(q.get("constructs")!) : null;
  if (botScene) {
    // The two nodes of #76's reference.
    const local = servers.find((s) => s.id === "deck-server/try")!;
    if (!alike) local.name = "Local";
    servers.push({ ...local, id: "vps", name: "Remote", address: "ssh://vps", remote: true, status: { ...local.status } });
  }
  // ?archive=tree (#262): ARCHIVES full of groups, worktrees and runs (src/standin-archive.ts).
  if (q.has("archive")) standGroups = archiveGroups;
  if (q.get("orchestra")) (trial as { orchestra?: boolean }).orchestra = true;
  const nodeKind = (q.get("node") ?? "live") as NodeScene;
  if (nodeKind === "mixed") {
    const local = servers.find((s) => s.id === "deck-server/try")!;
    servers.push({ ...local, id: "mixed/elder", name: "elder", address: "dev@elder.example.com", remote: true, machine: "dev@elder.example.com", status: { ...online, version: "0.8.0" } },
      { ...local, id: "mixed/far", name: "far", address: "dev@far.example.com", remote: true, machine: "dev@far.example.com", status: { state: "offline", error: "ssh dev@far.example.com: no answer within 20s" } });
    local.remote = true; local.machine = "dev@build-box.example.com";
  }
  const treeOf = (server: unknown) => {
    const s = srv(server ?? "herdr");
    if (!s.connected) throw new Error(`server ${s.id} is not connected`);
    if (s.id.startsWith("mixed/")) return trial;
    if (s.status.state === "offline") throw new Error(s.status.error ?? "offline");
    return s.id === "herdr" ? tree() : s.id === "deck-server/try" ? trial : { workspaces: [], tabs: [], panes: [], agents: [] };
  };
  // A headless Claude session (deck-server's `deck-server agent`) on the trial
  // server's w1:p2: it asks a question, then wants to write a file, and
  // answers each message with streamed text.
  const nodeScene = nodesScene({
    scene: nodeKind, emit, servers: () => servers, tree: (id) => treeOf(id),
    talks: { server: "deck-server/try", pane: "w1:p2", session: "fake-session" },
    session: (pane) => (scene ? `fake-${pane}` : null),
  });
  const agentEmit = (msg: Record<string, unknown>) => nodeScene.say(msg);
  // Test hook: `window.__deckSay(message)` is one more message of the talking chat's stream.
  (window as any).__deckSay = agentEmit;
  (window as any).__deckSession = (id: string) => agentEmit({ type: "system", subtype: "init", session_id: id, model: "claude-opus-5-5", permissionMode: "default" });
  const history = historyScene(q.get("history"), "fake-session", (len) => emit("deck://transcript", { session_id: "fake-session", len }));
  const agentAsk = (id: string, tool: string, input: Record<string, unknown>, extra: Record<string, unknown> = {}) =>
    agentEmit({ type: "control_request", request_id: id, request: { subtype: "can_use_tool", tool_name: tool, input, tool_use_id: `tu-${id}`, ...extra } });
  const agentSay = async (text: string) => {
    agentEmit({ type: "stream_event", event: { type: "message_start" } });
    agentEmit({ type: "stream_event", event: { type: "content_block_start", content_block: { type: "text" } } });
    for (const word of text.split(/(?<= )/)) { await new Promise((r) => setTimeout(r, 60)); agentEmit({ type: "stream_event", event: { type: "content_block_delta", delta: { type: "text_delta", text: word } } }); }
  };
  let agentStarted = false, sends = 0;
  const agentStart = () => {
    if (agentStarted) return;
    agentStarted = true;
    agentEmit({ type: "control_response", response: { subtype: "success", request_id: "deck-init", response: {
      commands: [{ name: "compact", description: "Clear history but keep a summary", argumentHint: "" }, { name: "review", description: "Review a pull request", argumentHint: "<pr>" }, { name: "init", description: "Create a CLAUDE.md", argumentHint: "" }],
      models: [{ value: "default", displayName: "Default (recommended)", description: "Opus for complex tasks" }, { value: "sonnet", displayName: "Sonnet", description: "Fast for everyday work" }, { value: "haiku", displayName: "Haiku", description: "Fastest" }] } } });
    agentEmit({ type: "system", subtype: "init", session_id: "fake-session", model: "claude-opus-5-5", permissionMode: "default" });
    if (!talkScene) agentEmit({ type: "user", message: { role: "user", content: "pick a file and write hi into it" } });
    // `?replay=20000`: as many lines at once, what a long session replays to a new window.
    for (let i = Number(q.get("replay") ?? 0); i > 0; i--) agentEmit({ type: "system", subtype: "status", session_id: "fake-session" });
    if (talkScene) { talkScene.start(agentEmit, agentAsk, agentSay); return; }
    void agentSay("I'll ask which file you want first. ").then(() => agentAsk("q1", "AskUserQuestion", { questions: [{ question: "Which file should I write into?", header: "File", multiSelect: false, options: [{ label: "a.txt", description: "next to the README" }, { label: "b.txt", description: "in the scratch folder" }] }] }));
  };
  const agentCall = async (method: string, params: Record<string, unknown>) => {
    console.debug("[stand-in] agent", method, JSON.stringify(params).slice(0, 200));
    if (method === "main") {
      // The trial server keeps the MAIN flag (orchestrators, ADR 0011).
      const roles = ((trial as { roles?: { pane_id: string; main: boolean }[] }).roles ??= []);
      const id = String(params.pane_id);
      const r = roles.find((x) => x.pane_id === id) ?? (roles.push({ pane_id: id, main: false }), roles[roles.length - 1]);
      r.main = params.on === true;
      nodeScene.changed("deck-server/try");
      return { pane_id: id, main: r.main };
    }
    if (method === "respond") {
      const id = String(params.request_id);
      agentEmit({ type: "deck_resolved", request_id: id });
      if (id === "q1") {
        await agentSay("Writing it now. ");
        agentAsk("w1", "Write", { file_path: "C:\\Temp\\scratch\\a.txt", content: "hi\n" }, { description: "a.txt", permission_suggestions: [{ type: "setMode", mode: "acceptEdits", destination: "session" }] });
      } else {
        await agentSay("Done: the file has **hi** in it.");
        agentEmit({ type: "result", subtype: "success", is_error: false, result: "Done" });
      }
    } else if (method === "send") {
      agentEmit({ type: "user", message: { role: "user", content: String(params.text) } });
      await agentSay("Here is a streamed answer to your message, word by word, the way the headless session writes it. ");
      agentEmit({ type: "result", subtype: "success", is_error: false, result: "ok" });
    } else if (method === "set") {
      agentEmit({ type: "deck_settings", ...(params.permission_mode ? { permission_mode: params.permission_mode } : {}), ...("model" in params ? { model: params.model } : {}) });
    } else if (method === "attach") {
      return { path: `/tmp/deck-attachments/${String(params.upload)}/${String(params.name)}`, size: 0 };
    } else if (method === "interrupt") {
      agentEmit({ type: "result", subtype: "error_during_execution", is_error: true, result: "Interrupted by the user" });
    }
    return { queued: false };
  };
  // Test hook: what the page asked of the stand-in, by command and by event (behaviour.mjs
  // checks that a theme switch reads, subscribes and sends nothing).
  const calls = ((window as any).__deckCalls ??= { invoke: {}, listen: {} }) as { invoke: Record<string, number>; listen: Record<string, number> };
  const envVersion = (text?: string) => (text == null ? "absent" : `v:${text}`);
  const invoke = async (cmd: string, args: Record<string, unknown>): Promise<unknown> => {
    calls.invoke[cmd] = (calls.invoke[cmd] ?? 0) + 1;
    // Test hook: `window.__deckAnswer(cmd, args)` answers in the stand-in's place, late or with an error; `undefined` leaves it to it.
    const own = await (window as any).__deckAnswer?.(cmd, args);
    if (own !== undefined) return own;
    await new Promise((r) => setTimeout(r, 30));
    // Test hook: the commands (and `machine_call` methods) that fail, each with its reason.
    const refused = (window as any).__deckRefuse?.[cmd === "machine_call" ? String(args.method) : cmd];
    if (refused) throw new Error(refused);
    const logged = pulls?.(cmd, args);
    if (logged !== undefined) return logged;
    switch (cmd) {
      case "node_state": if (legacy) throw new Error(`Command ${cmd} not found`); setTimeout(agentStart, 200); return nodeScene.call(cmd, args);
      // Test hook: `window.__deckFate` is what the node says of a message; else it is of an older build.
      case "node_fate": return (window as any).__deckFate ?? null;
      case "node_ack": case "node_told": case "node_dir": case "node_ask": case "lanes_get": case "chat_open": case "chat_close": case "chat_ack": return nodeScene.call(cmd, args);
      case "node_command": {
        // Test hooks: `window.__deckSent` is every message the page gave to a chat; `window.__deckSession(id)`
        // puts the talking chat into another session.
        if (args.method === "send" || args.method === "rewind") ((window as any).__deckSent ??= []).push({ pane: args.paneId, method: args.method, ...(args.params as object) });
        // `?sendlag=MS`: a slow link, the message is so long on its way (scripts/visual/chat-send.mjs).
        if (args.method === "send" && q.has("sendlag")) await new Promise((r) => setTimeout(r, Number(q.get("sendlag"))));
        // `?send=refused`: every other message is refused, the first one too.
        if (args.method === "send" && q.get("send") === "refused" && ++sends % 2) return { state: "refused", error: "the disk is full" };
        // `?send=unsure`: the link breaks before every other answer; that message did not arrive.
        if (args.method === "send" && q.get("send") === "unsure" && ++sends % 2) { await new Promise((r) => setTimeout(r, 1200)); return { state: "not_confirmed", error: "the link broke before the answer" }; }
        // `?send=confirmed`: the link breaks after the server took it; asked again, it says so (src-tauri/src/node/ops.rs).
        const broke = args.method === "send" && q.get("send") === "confirmed" ? 1500 : 0;
        try { return { state: "ok", result: await agentCall(String(args.method), { ...((args.params ?? {}) as Record<string, unknown>), pane_id: args.paneId }).then(async (r) => { if (broke) await new Promise((f) => setTimeout(f, broke)); return r; }) }; }
        catch (e) { return { state: "refused", error: String(e) }; }
      }
      case "transcript_part": if ((window as any).__deckPart) return (window as any).__deckPart(Number(args.offset)); if (!history) throw new Error("nothing was left out"); return history.part(Number(args.offset));
      case "agent_call": if (scene && ["reports", "reply", "run_close", "run_restore"].includes(String(args.method))) return scene.call(String(args.method), args.params as Record<string, unknown>); return agentCall(String(args.method), (args.params ?? {}) as Record<string, unknown>);
      case "transcript_read_before": if (history) return history.before(Number(args.before)); return { session_id: args.sessionId, path: "", start: 0, end: 0, len: 0, lines: [] };
      // Test hook: `window.__deckTranscript` (JSONL lines) is the conversation the chat reads.
      case "transcript_read": if (history && args.sessionId === "fake-session") return history.read(Number(args.from ?? 0)); if (scene) return scene.transcript(String(args.sessionId), Number(args.from ?? 0)); if ((window as any).__deckTranscript) { const lines = (window as any).__deckTranscript as string[]; return { session_id: args.sessionId, path: "", start: 0, end: lines.length, len: lines.length, lines: lines.slice(Number(args.from ?? 0)) }; } return { session_id: args.sessionId, path: "", start: 0, end: 0, len: 0, lines: [] };
      case "transcript_watch": case "transcript_mtimes": return cmd === "transcript_mtimes" ? {} : null;
      case "herdr_tree": return treeOf(legacy ? null : args.server);
      case "servers_list": case "servers_seen":
        if (legacy) throw new Error(`Command ${cmd} not found`);
        if (cmd === "servers_seen") servers.forEach((s) => (s.new = false));
        return view();
      case "servers_scan": await new Promise((r) => setTimeout(r, 400)); return view();
      case "server_connect": { const s = srv(args.id); s.connected = true; return changed(); }
      case "server_disconnect": { const s = srv(args.id); s.connected = false; s.new = false; return changed(); }
      case "server_stop": { const s = srv(args.id); s.connected = false; s.status = { state: "offline" } as typeof s.status; return changed(); }
      case "server_rename": { const s = srv(args.id); s.name = String(args.name).trim() || s.id; return changed(); }
      case "server_probe": { await new Promise((r) => setTimeout(r, 900)); return probe(String(args.user), String(args.host), Number(args.port)).map(({ key: _k, ...p }) => p); }
      case "server_add_host": {
        const found = probe(String(args.user), String(args.host), Number(args.port));
        const sockets = args.sockets as string[];
        for (const p of found) {
          const s = servers.find((x) => x.id === p.id);
          const on = sockets.includes(p.socket);
          if (s) { s.connected ||= on; s.found = true; continue; }
          servers.push({ id: p.id, name: `${p.name} @ ${p.key}`, kind: p.kind, address: `${p.key}:${p.socket}`, connected: on, manual: on, found: true, new: false, remote: true, machine: p.key, status: { state: "online", version: p.version, protocol: p.protocol } });
        }
        return changed();
      }
      case "server_remove_host": {
        for (let i = servers.length - 1; i >= 0; i--) if (servers[i].machine === args.machine) servers.splice(i, 1);
        const i = unreachable.findIndex((m) => m.machine === args.machine); if (i >= 0) unreachable.splice(i, 1);
        return changed();
      }
      case "server_forget": { const i = servers.findIndex((x) => x.id === args.id); if (i >= 0) servers.splice(i, 1); return changed(); }
      case "herdr_pane_read": {
        const paneId = String(args.paneId);
        // Test hook: a page script may script the snapshots (`window.__deckPaneRead`)
        // and raise events (`window.__deckEmit`) to drive the pane view.
        const hook = (window as any).__deckPaneRead as ((paneId: string, lines: number) => unknown) | undefined;
        if (hook) return { read: hook(paneId, Number(args.lines)) };
        if (args.server === "deck-server/try") return { read: { text: `PS C:\\Temp\\scratch> # deck-server · ${paneId}\nPS C:\\Temp\\scratch> `, revision: 0 } };
        if (paneId === "w1:p1") return { read: transcript() };
        return { read: { text: `PS ${panes.find((p) => p.pane_id === paneId)?.cwd ?? "C:\\"}> echo ${paneId}\n${paneId}\nPS> `, revision: 0 } };
      }
      case "herdr_pane_send_text": case "herdr_pane_send_keys": console.debug("[stand-in]", cmd, JSON.stringify(args)); return null;
      case "herdr_focus": return null;
      case "clipboard_read_text": return navigator.clipboard.readText().catch(() => "");
      case "clipboard_write_text": return navigator.clipboard.writeText(String(args.text)).catch(() => undefined);
      case "diag_log": console.warn("[diag]", args.line); return null;
      case "herdr_action": {
        const action = String(args.action), target = args.id as string | null;
        if (action === "workspace.create") {
          const w = id("w"); workspaces.push({ workspace_id: w, number: workspaces.length + 1, label: `new-${w}`, focused: false, pane_count: 1, tab_count: 1, active_tab_id: `${w}:t1`, agent_status: "unknown" });
          tabs.push({ tab_id: `${w}:t1`, workspace_id: w, number: 1, label: "1", focused: true, pane_count: 1, agent_status: "unknown" });
          panes.push({ pane_id: `${w}:p1`, terminal_id: id("t"), workspace_id: w, tab_id: `${w}:t1`, focused: true, cwd: "C:\\", agent: null, title: "pwsh", agent_status: "unknown" });
        } else if (action === "tab.create" && target && args.server === "deck-server/try") {
          const t = `${target}:${id("new")}`, at = { workspace_id: target, tab_id: t, focused: false, agent_status: "idle" };
          trial.tabs.push({ ...at, number: trial.tabs.length + 1, label: String(trial.tabs.length + 1), pane_count: 1 });
          trial.panes.push({ ...at, pane_id: `${t}:p1`, terminal_id: id("t"), cwd: "C:\\Temp\\scratch", agent: "deck-claude" });
          setTimeout(() => emit("herdr://event", { server: args.server, event: "layout_updated" }), 10);
          return { root_pane: { pane_id: `${t}:p1` } };
        } else if (action === "tab.create" && target) {
          const t = `${target}:${id("t")}`; tabs.push({ tab_id: t, workspace_id: target, number: tabs.length + 1, label: String(tabs.length + 1), focused: false, pane_count: 1, agent_status: "unknown" });
          panes.push({ pane_id: `${t}:p1`, terminal_id: id("t"), workspace_id: target, tab_id: t, focused: false, cwd: "C:\\", agent: null, title: "pwsh", agent_status: "unknown" });
        } else if (action === "tab.rename" && target) {
          const t = (args.server === "deck-server/try" ? trial.tabs : tabs).find((x) => x.tab_id === target); if (t) t.label = String((args.options as { label?: string } | null)?.label ?? t.label);
        } else if (action === "tab.close" && target) {
          for (let i = panes.length - 1; i >= 0; i--) if (panes[i].tab_id === target) panes.splice(i, 1);
          const i = tabs.findIndex((t) => t.tab_id === target); if (i >= 0) tabs.splice(i, 1);
        } else if (action === "pane.close" && target) {
          const i = panes.findIndex((p) => p.pane_id === target); if (i >= 0) panes.splice(i, 1);
        } else if (action === "pane.split" && target) {
          const src = panes.find((p) => p.pane_id === target);
          if (src) {
            panes.push({ pane_id: `${src.tab_id}:${id("p")}`, terminal_id: id("t"), workspace_id: src.workspace_id, tab_id: src.tab_id, focused: false, cwd: src.cwd, agent: null, title: "pwsh", agent_status: "unknown" });
            const tb = tabs.find((t) => t.tab_id === src.tab_id); if (tb) tb.pane_count++;
          }
        } else if (action === "workspace.close" && target) {
          const w = workspaces.find((x) => x.workspace_id === target);
          if (w && !w.worktree && workspaces.some((x) => x.worktree?.repo_name === w.label) && !(args.options as any)?.close_group) throw new Error("the server refused workspace.close: workspace_group_close_required");
          for (let i = panes.length - 1; i >= 0; i--) if (panes[i].workspace_id === target) panes.splice(i, 1);
          for (let i = tabs.length - 1; i >= 0; i--) if (tabs[i].workspace_id === target) tabs.splice(i, 1);
          const i = workspaces.findIndex((x) => x.workspace_id === target); if (i >= 0) workspaces.splice(i, 1);
        }
        setTimeout(() => emit("herdr://event", { server: String(args.server ?? "herdr"), event: "layout_updated" }), 10);
        return null;
      }
      case "notify": console.info("[notify]", args.title, "—", args.body); return null;
      // `?update=1` in the browser (or `postponed`) shows update offers; PREVIEW has a newer one, and STABLE then goes back.
      case "update_check": {
        if (!new URLSearchParams(location.search).has("update")) return null;
        return args.preview ? { version: "9.10.0-preview.1", older: false } : { version: "9.9.9", older: false };
      }
      case "update_install": await new Promise((r) => setTimeout(r, 1500)); return null;
      case "fs_call": {
        // A deck-server on another machine keeps folders in its user's home (/home/me).
        const typed = String(args.path).trim();
        const path = typed.startsWith("/home/me") ? typed : `/home/me/${typed.replace(/^~/, "").replace(/^[\/]+/, "")}`.replace(/\/$/, "");
        if (/(^|\/)\.\.(\/|$)/.test(typed)) throw new Error(`the server refused deck.fs.stat: ${typed} leads outside your home folder /home/me`);
        const made = ((window as any).__deckMade ??= new Set<string>()) as Set<string>;
        if (args.method === "mkdir") made.add(path);
        const exists = made.has(path) || path === "/home/me/notes";
        return { path, exists, dir: exists, home: "/home/me" };
      }
      case "repos_list": return { folders: [{ name: "atlas", root: "/home/me/work/atlas", git: true }, { name: "notes", root: "/home/me/notes", git: false }] };
      // deck-server's `deck.accounts.*`; `?signin=1` starts with a machine that has no login.
      case "accounts_call": {
        const p = (args.params ?? {}) as Record<string, unknown>;
        const list = () => ({ ...accounts, managed: true, signedIn: accounts.activeAccountNumber !== null });
        switch (String(args.method)) {
          case "list": return list();
          case "switch": {
            const n = Number(p.number); accounts.activeAccountNumber = n;
            for (const a of accounts.accounts) a.active = a.number === n;
            return list();
          }
          case "remove": accounts.accounts = accounts.accounts.filter((a) => a.number !== Number(p.number)); return list();
          case "autoswitch.get": return { ...((window as any).__deckAuto ??= { enabled: true, order: [], excluded: [], configured: false }) };
          case "autoswitch.set": {
            const cur = ((window as any).__deckAuto ??= { enabled: true, order: [], excluded: [], configured: false });
            (window as any).__deckAuto = { ...cur, ...Object.fromEntries(Object.entries(p).filter(([, v]) => v !== undefined)), configured: true };
            return { ...(window as any).__deckAuto };
          }
          case "login.start": return { login_id: "stand-in", url: "https://claude.com/cai/oauth/authorize?code=true&state=stand-in" };
          case "login.finish": {
            if (!String(p.code ?? "").trim() || String(p.code).includes("bad")) throw new Error("the code was not accepted (it is single-use and expires quickly): start the sign-in again");
            const n = Math.max(0, ...accounts.accounts.map((a) => a.number)) + 1;
            const first = accounts.activeAccountNumber === null || p.activate === true;
            accounts.accounts.push({ number: n, email: `new${n}@example.com`, active: first, usageStatus: "ok", usage: { fiveHour: { pct: 0 }, sevenDay: { pct: 0 } } });
            if (first) { accounts.activeAccountNumber = n; for (const a of accounts.accounts) a.active = a.number === n; }
            return { ...list(), added: n };
          }
          default: throw new Error(`unknown accounts method ${args.method}`);
        }
      }
      // `?xfer=1`: clone, GitHub sign-in and COPY TO / MOVE TO answer like a deck-server would.
      case "usage_call": return usage(String(args.server), String(args.method), args.params as Record<string, unknown>);
      case "usage_cancel": return null;
      case "health_view": case "health_cancel": case "health_detail": case "health_window": return health.call(cmd, args);
      case "machine_call": {
        const m = String(args.method), p = (args.params ?? {}) as Record<string, unknown>;
        const jobs = ((window as any).__deckJobs ??= new Map<string, { kind: string; at: number; extra: Record<string, unknown> }>()) as Map<string, { kind: string; at: number; extra: Record<string, unknown> }>;
        const gh = (window as any).__deckGitHub ??= { signedIn: false, polls: 0 };
        const job = (kind: string, extra: Record<string, unknown> = {}) => { const id = `${kind}-${jobs.size + 1}`; jobs.set(id, { kind, at: Date.now(), extra }); return id; };
        const age = (id: string) => Date.now() - (jobs.get(id)?.at ?? 0);
        // Test hook: a script's own way to a real server, for `deck.construct.*` alone.
        if (m.startsWith("deck.construct.") && (window as any).__deckFeed) return (window as any).__deckFeed(String(args.server), m, p);
        if (m.startsWith("deck.construct.")) {
          if (!botScene) throw new Error("invalid request: unknown variant");
          return botScene(String(args.server), m, p);
        }
        if (isOrch(m)) {
          if (!orchestrated || args.server !== "deck-server/try") throw new Error(`the server refused ${m}: unknown_method: unknown method ${m}`);
          return orchestrated(m, p);
        }
        // `?ice`: a deck-server that checks the commands of its runs, one rule off, one run locked.
        if (q.has("ice") && m.startsWith("deck.guard.")) {
          const rule = (id: string, action: "deny" | "ask", reason: string) => ({ id, action, tools: "Bash", patterns: [id], reason, builtin: true, on: true });
          const ice = ((window as any).__deckIce ??= { enabled: true, problems: [], file: "/home/me/.config/deck-server/guard.toml", locked: [{ pane_id: "w1:p2", since_ms: 1, reason: "rm-root: the command would delete a whole home folder" }],
            rules: [rule("rm-root", "deny", "deletes a whole disk or a home folder"), rule("force-push", "ask", "rewrites the history of a shared branch; the others lose what they have built on it"), { ...rule("drop-table", "ask", "deletes a table of a database"), on: false }] });
          if (p.enabled !== undefined) ice.enabled = p.enabled;
          if (Array.isArray(p.off)) for (const r of ice.rules) r.on = !p.off.includes(r.id);
          if (m === "deck.guard.unlock") ice.locked = [];
          return structuredClone(ice);
        }
        // `?persona=1`: a node with the Slack plugins; `persona=late`: the model does not answer in time.
        if (q.has("persona") && (m === "plugin.list" || m === "plugin.log.list" || m.startsWith("deck.persona."))) {
          const x = ((window as any).__deckPersona ??= { group: "deck.slack-bot", title: "Slack bot", plugins: ["deck.slack-send", "deck.slack-tasks"], enabled: true, preview: true,
            text: "You are a calm, exquisitely polite concierge.\n\n- dry humour, never at the user's cost\n- addresses people as **sir** or **madam**",
            failure: q.get("persona") === "late" ? { at_ms: Date.now() - 60_000, why: "no answer within 5 seconds" } : null });
          if (m === "plugin.log.list") return { logs: [] };
          if (m === "plugin.list") return { plugins: [["deck.slack-send", "Slack: send as the bot"], ["deck.slack-tasks", "Slack: tasks for MAIN"]].map(([plugin_id, name]) => ({ plugin_id, name, version: "0.1.0", plugin_root: `/home/me/plugins/${plugin_id}`, enabled: true, description: name })) };
          if (m === "deck.persona.list") return { personas: [{ ...x }] };
          if (m === "deck.persona.set") { if (p.enabled !== undefined) x.enabled = p.enabled; if (p.text !== undefined) x.text = p.text; return x; }
          await new Promise((r) => setTimeout(r, 400));
          if (q.get("persona") === "late") return { text: p.message, why: "no answer within 20 seconds", left: [], ms: 20_000 };
          return { text: `I regret to report, sir: ${p.message}`, why: null, left: [{ text: "I put the old version back", why: "a number changed" }], ms: 2840, context: { ownerDisplayName: "Ann", recipientDisplayName: null, isOwnerRecipient: p.scene === "owner", isDirectMessage: p.scene !== "first", isFirstBotMessageInThread: p.scene === "first" ? true : null, isAutomatedMessage: null, isDelegatedMessage: null, isTopLevelMessage: p.scene !== "first" } };
        }
        switch (m) {
          case "deck.git.clone.start": {
            const path = String(p.path).replace(/^~/, "/home/me");
            if ((window as any).__deckMade?.has(path) || path === "/home/me/notes") throw new Error(`the server refused deck.git.clone.start: ${path} is not empty — pick another folder (a clone goes into a new or empty one)`);
            return { job: job("clone", { url: p.url, path }), path };
          }
          case "deck.git.clone.status": case "deck.git.clone.cancel": {
            const j = jobs.get(String(p.job))!; const t = age(String(p.job));
            if (m.endsWith("cancel")) j.extra.cancelled = true;
            if (j.extra.cancelled) return { state: "cancelled", phase: "", percent: null, message: "cancelled" };
            if (/private/.test(String(j.extra.url)) && !gh.signedIn) return t < 800 ? { state: "running", phase: "Cloning", percent: null } : { state: "failed", phase: "Cloning", message: "remote: Repository not found.\nfatal: repository 'https://github.com/o/private.git/' not found", auth: true, github: true, path: j.extra.path };
            const phases: [string, number][] = [["Counting objects", 100], ["Receiving objects", 37], ["Receiving objects", 81], ["Resolving deltas", 64]];
            const i = Math.floor(t / 700);
            return i < phases.length ? { state: "running", phase: phases[i][0], percent: phases[i][1], path: j.extra.path } : { state: "done", phase: "Resolving deltas", percent: 100, path: j.extra.path };
          }
          // `?rig=old`: a deck-server from before RIG CONTROL. A reboot takes a moment, with the link gone meanwhile.
          case "deck.server.info": case "deck.server.restart": {
            const rig = ((window as any).__deckRig ??= { started: 1, changed: 0, until: 0 }) as { started: number; changed: number; until: number };
            if (args.server !== "deck-server/try") return { version: "0.10.0", commit: "70314e7295e0", updates: true };
            if (q.has("update")) {
              const u = ((window as any).__deckUpd ??= { channel: "stable", release: "9.8.0", started: 1, until: 0 }) as { channel: string; release: string; started: number; until: number };
              if (Date.now() < u.until) throw new Error("link down");
              const latest = u.channel === "preview" ? "9.10.0-preview.1" : "9.9.9";
              const available = u.release !== latest ? { version: latest, commit: "c0ffee0", older: u.channel === "stable" && u.release === "9.10.0-preview.1" } : null;
              return { version: "0.10.0", commit: "70314e7295e0", updates: true, os: "linux", started_ms: u.started, can_restart: true,
                update: { channel: u.channel, off: null, release: u.release, available, checked_ms: 1, installing: false, error: null } };
            }
            if (q.get("rig") === "old") return { version: "0.9.5", commit: null, updates: false };
            if (m.endsWith("restart")) { const before = rig.started; rig.until = Date.now() + 2500; rig.started = rig.until; return { started_ms: before }; }
            if (Date.now() < rig.until) throw new Error("link down");
            return { version: "0.9.5", commit: null, updates: false, os: "linux", started_ms: rig.started, can_restart: true, restart_pending: rig.changed > rig.started, restart_error: null };
          }
          case "deck.server.update.check": {
            const u = ((window as any).__deckUpd ??= { channel: "stable", release: "9.8.0", started: 1, until: 0 }); u.channel = p.channel ?? u.channel;
            return invoke("machine_call", { ...args, method: "deck.server.info" });
          }
          case "deck.server.update.install": {
            // `?update=postponed`: an older server that would lose what waits there.
            if (new URLSearchParams(location.search).get("update") === "postponed") return { postponed: { why: "stops", turns: ["w1:p1"], holds: ["w1:p2"], away: [], error: null } };
            const u = (window as any).__deckUpd; const before = u.started;
            u.release = u.channel === "preview" ? "9.10.0-preview.1" : "9.9.9"; u.until = Date.now() + 3000; u.started = u.until;
            return { started_ms: before };
          }
          case "deck.harness.sync.put": { (window as any).__deckPut = p.objects; ((window as any).__deckPuts ??= []).push([args.server, Object.keys(p.objects as object)]); const rig = ((window as any).__deckRig ??= { started: 1, changed: 0, until: 0 }); if (args.server === "deck-server/try") rig.changed = Date.now(); return { written: Object.keys(p.objects as object), objects: [] }; }
          case "deck.harness.sync.record": return { last_sync_ms: Date.now() };
          case "deck.harness.sync.render": return { written: [], removed: [], skipped: [] };
          case "deck.secrets.read": {
            const env = ((window as any).__deckEnv ??= new Map<string, string>([["deck-server/try", "# fake values\nFAKE_TOKEN=not-a-secret\nexport FAKE_URL=\"http://example.invalid/a b\"\n"]])) as Map<string, string>;
            const text = env.get(String(args.server));
            return { path: "/home/me/.claude/.env", exists: text != null, text: text ?? "", version: envVersion(text) };
          }
          case "deck.secrets.replace": {
            const env = (window as any).__deckEnv as Map<string, string>;
            const replaced = p.was === envVersion(env.get(String(args.server)));
            if (replaced) env.set(String(args.server), String(p.text));
            return { path: "/home/me/.claude/.env", replaced };
          }
          case "deck.github.status": return { available: true, signed_in: gh.signedIn, user: gh.signedIn ? "octo" : null };
          case "deck.github.logout": gh.signedIn = false; return { available: true, signed_in: false, user: null };
          case "deck.github.login.start": gh.polls = 0; return { login_id: "gh-1" };
          case "deck.github.login.status": {
            gh.polls++;
            if (gh.polls < 2) return { state: "installing" };
            if (gh.polls < 5) return { state: "pending", user_code: "938E-09BA", verification_uri: "https://github.com/login/device" };
            gh.signedIn = true;
            return { state: "done", user: "octo", user_code: "938E-09BA", verification_uri: "https://github.com/login/device" };
          }
          case "deck.transfer.export.start": return { job: job("export", { params: p }) };
          case "deck.transfer.import.start": {
            if (p.kind === "repo" && String(p.path) === "~/notes") throw new Error("the server refused deck.transfer.import.start: /home/me/notes is already taken on this machine — pick another name");
            return { job: job("import", { kind: p.kind, path: p.kind === "repo" ? String(p.path).replace(/^~/, "/home/me") : null }), path: p.kind === "repo" ? String(p.path).replace(/^~/, "/home/me") : null };
          }
          case "deck.transfer.import.commit": { const j = jobs.get(String(p.job))!; j.at = Date.now(); j.extra.committed = true; return { job: p.job }; }
          // HARNESS › SYNC: two machines with one row of most kinds; skips are kept for the page's lifetime.
          case "deck.harness.sync.manifest": {
            const here = args.server !== "deck-server/try";
            const o = (id: string, hash: string) => ({ id, scope: "", kind: id.split("/")[0], name: id.slice(id.indexOf("/") + 1), hash, mtime_ms: Date.now() });
            return { machine: here || (window as any).__deckSameMachine ? "pc" : "node", clients: ["codex"], objects: here ? [o("instructions/CLAUDE.md", "aa11"), o("mcp/gh", "bb22"), o("skill/sql-pro", "cc33"), o("skill/deploy", "dd44")] : [o("instructions/CLAUDE.md", "aa99"), o("skill/sql-old-name", "cc33"), o("agent/tester", "ee55")] };
          }
          case "deck.harness.sync.compare": {
            const here = args.server !== "deck-server/try";
            const r = (id: string, a: string | null, b: string | null, status: string, action: string) => ({ id, scope: "", kind: id.split("/")[0], name: id.slice(id.indexOf("/") + 1), description: null, here: here ? a : b, there: here ? b : a, base: null, here_mtime_ms: Date.now(), there_mtime_ms: Date.now(), status: here || status === "conflict" ? status : status === "newhere" ? "newthere" : "newhere", action: here || status === "conflict" ? action : action === "push" ? "pull" : "push" });
            return { last_sync_ms: 0, skipped: [...((window as any).__deckSkip ?? [])], rows: [r("instructions/CLAUDE.md", "aa11", "aa99", "conflict", "none"), r("mcp/gh", "bb22", null, "newhere", "push"), r("skill/sql-pro", "cc33", null, "newhere", "push"), r("skill/deploy", "dd44", null, "newhere", "push"), r("skill/sql-old-name", null, "cc33", "newthere", "pull"), r("agent/tester", null, "ee55", "newthere", "pull")] };
          }
          case "deck.harness.sync.skip": {
            const kept = ((window as any).__deckSkip ??= new Set<string>()) as Set<string>;
            for (const id of p.ids as string[]) p.skip ? kept.add(id) : kept.delete(id);
            return { skipped: [...kept] };
          }
          case "deck.harness.sync.get": return { objects: Object.fromEntries((p.ids as string[]).map((id) => [id, loadScene?.parts(String(args.server)) ?? { json: { from: args.server } }])) };
          case "deck.transfer.remove.start": return { job: job("remove") };
          case "deck.transfer.conflicts": return { existing: ((p.items as string[]) ?? []).filter((i) => i === "CLAUDE.md") };
          case "deck.transfer.finish": case "deck.transfer.cancel": return {};
          case "deck.transfer.status": {
            const j = jobs.get(String(p.job))!; const t = age(String(p.job));
            if (t < 1200) return { state: "running", phase: j.kind === "export" ? "Packing history" : j.kind === "import" ? "Checking out main" : "Removing", percent: Math.round(t / 12) };
            if (j.kind === "export") return { state: "done", phase: "Packing sessions", percent: 100, size: 3_400_000, fingerprint: {} };
            if (j.kind === "import" && j.extra.kind === "harness") return { state: "done", percent: 100, copied: ["skills/deploy"], skipped: ["CLAUDE.md"], renamed: [] };
            if (j.kind === "import") return { state: "done", percent: 100, path: j.extra.path, worktrees: [{ path: j.extra.path, branch: "main", root: true }], sessions: [{ id: "fake-session", cwd: j.extra.path }] };
            return { state: "done", percent: 100 };
          }
          default: throw new Error(`the server refused ${m}: unknown method`);
        }
      }
      case "transfer_relay": (window as any).__deckRelay = Date.now(); return { relay: "relay-1" };
      case "transfer_relay_status": { const t = Date.now() - (window as any).__deckRelay; const size = 3_400_000; return { sent: Math.min(size, Math.round(size * t / 2000)), size, done: t >= 2000, error: null }; }
      case "transfer_open": console.info("[stand-in] transfer_open", JSON.stringify(args)); return { resumed: (args.sessions as unknown[]).length };
      case "open_external": console.info("[stand-in] open", args.url); return null;
      case "harness_scan": return loadScene ? loadScene.scan(String(args.server ?? "")) : [{ key: "personal", name: "Personal", root: "C:/Users/me/.claude", personal: true, exists: true, items: [
        { kind: "claude_md", name: "CLAUDE.md", path: "C:/Users/me/.claude/CLAUDE.md", size: 1200, mtime_ms: Date.now(), local: false, tags: [] },
        { kind: "settings", name: "settings.json", path: "C:/Users/me/.claude/settings.json", size: 300, mtime_ms: Date.now(), local: false, tags: [] },
        { kind: "skill", name: "deploy", path: "C:/Users/me/.claude/skills/deploy/SKILL.md", size: 900, mtime_ms: Date.now(), local: false, description: "ship it", tags: ["ops"] },
        ...(new URLSearchParams(location.search).has("hacks") ? ["week-report", "review", "hotfix"].map((name) => ({ kind: name === "review" ? "command" : "skill", name, path: `C:/Users/me/.claude/${name === "review" ? "commands/review.md" : `skills/${name}/SKILL.md`}`, size: 900, mtime_ms: Date.now(), local: false, tags: [] })) : []),
        { kind: "agent", name: "reviewer", path: "C:/Users/me/.claude/agents/reviewer.md", size: 700, mtime_ms: Date.now(), local: false, tags: [] },
      ] }, { key: "atlas", name: "atlas", root: "C:/Workspace/atlas", personal: false, exists: true, items: [
        { kind: "claude_md", name: "CLAUDE.md", path: "C:/Workspace/atlas/CLAUDE.md", size: 4200, mtime_ms: Date.now() - 86400e3, local: false, tags: [] },
        { kind: "command", name: "release-notes-for-the-whole-quarter", path: "C:/Workspace/atlas/.claude/commands/release-notes-for-the-whole-quarter.md", size: 2600, mtime_ms: Date.now() - 3600e3, local: true, description: "collect merged pull requests since the last tag and write release notes grouped by area", tags: ["release", "docs"] },
        { kind: "rule", name: "tests", path: "C:/Workspace/atlas/.claude/rules/tests.md", size: 410, mtime_ms: Date.now(), local: false, tags: [] },
      ] }];
      // A skill shows its YAML frontmatter; other files plain text.
      case "harness_read": return loadScene?.read(String(args.path)) ?? (/SKILL\.md$/.test(String(args.path)) ? "---\nname: deploy\ndescription: ship it\ntags:\n  - ops\n---\n# Deploy\n\nRun the release pipeline." : "# stand-in\n\nfile text");
      // Per-server views: the remote box answers like a deck-server older than this Deck.
      case "archive_list": {
        if (String(args.server).includes("build-box")) throw new Error("the server refused deck.archive.scan: not a deck machine method");
        if (q.has("archive")) return archiveScene(String(args.server));
        const now = Date.now();
        return [{ id: `${args.server}-a1b2c3d4-0000-0000-0000-000000000000`.slice(-36), source: "claude", label: "netrunner-deck", cwd: "C:/Workspace/netrunner-deck", linked_worktree: false,
          sessions: [{ tab_label: "", agent: "claude", session_id: "x", cwd: "C:/Workspace/netrunner-deck", resumable: true, title: "Sidebar section headers" }],
          last_active_ms: now - 3600_000, prompt: `a session on ${args.server}`, prompts: 3, summary_state: "none", status: "closed", server: args.server },
        // A ready description long enough to wrap, a restored one, and a linked worktree.
        { id: `${args.server}-b2c3d4e5-0000-0000-0000-000000000000`.slice(-36), source: "claude", label: "netrunner-deck", cwd: "C:/Workspace/netrunner-deck", linked_worktree: false,
          sessions: [{ tab_label: "review", agent: "claude", session_id: "y", cwd: "C:/Workspace/netrunner-deck", resumable: true }, { tab_label: "", agent: "claude", session_id: "z", cwd: "C:/Workspace/netrunner-deck", resumable: false }],
          last_active_ms: now - 7200_000, prompt: "p", prompts: 9, summary: "Reworked the sidebar section headers into one component, unified their height and arrow position, and moved the sessions mode badge next to the arrow so that nothing jumps when the mode changes or the list scrolls.", summary_state: "ready", status: "restored", restored_workspace_id: "w7", server: args.server },
        { id: `${args.server}-c3d4e5f6-0000-0000-0000-000000000000`.slice(-36), source: "claude", label: "netrunner-deck", cwd: "C:/Workspace/netrunner-deck.wt/harness-ui", repo_root: "C:/Workspace/netrunner-deck", linked_worktree: true,
          sessions: [{ tab_label: "", agent: "claude", session_id: "q", cwd: "C:/Workspace/netrunner-deck.wt/harness-ui", resumable: true }],
          last_active_ms: now - 86400_000, prompt: "restyle the harness tab", prompts: 4, summary_state: "none", status: "closed", server: args.server }];
      }
      // "Personal" holds only repos of another machine: no server section here draws it.
      case "archive_groups_get": return standGroups;
      case "archive_groups_set": if ((window as any).__deckGroupsFail) throw new Error("the disk is full"); ((window as any).__deckGroupSaves ??= []).push(args.groups); standGroups = args.groups as typeof standGroups; return standGroups;
      // `?uplink=many`: a long log on two nodes (src/standin-uplink.ts).
      // A fresh pull with PR links and a long title, and an older "already up to date" one.
      case "uplink_list": case "uplink_seen": case "uplink_remove": return { updates: [
        { id: "u2", repo: "netrunner-deck", path: "C:/Workspace/netrunner-deck", branch: "main", from: "af81b7e", to: "c41d09a", at_ms: Date.now() - 300_000, seen: cmd !== "uplink_list" ? true : false, server: "deck-server/try", commits: [
          { sha: "c41d09a1", title: "feat(ui): archive and harness on the session tree's shapes, one column grid for every level, stable widths while deleting", pr: 214, url: "https://example.invalid/pull/214", author: "octo", at_ms: Date.now() - 900_000 },
          { sha: "b77e2c03", title: "fix(server): pulls run outside Deck are logged from the reflog", pr: null, url: null, author: "someone-with-a-very-long-name", at_ms: Date.now() - 3600_000 },
        ] },
        { id: "u1", repo: "netrunner-deck", path: "C:/Workspace/netrunner-deck", branch: "main", from: "1db958d", to: "2ab34cd", at_ms: Date.now() - 86400_000, commits: [], seen: true, server: "deck-server/try" }] };
      case "uplink_scan": return 0;
      case "uplink_sync": case "uplink_fetch": return {};
      case "quickhacks_get": return { collapsed: false, hacks: [
        { id: "h1", name: "deploy", kind: "skill", source: "personal", path: "C:/Users/me/.claude/skills/deploy/SKILL.md", description: "ship it" },
        { id: "h2", name: "review", kind: "command", source: "personal", path: "/home/dev/.claude/commands/review.md", server: "dev@build-box.example.com/deck-server" },
        // ?hacks=1 (#60-#62): long hints, no metadata, two of one name, one the node does not have, an unknown icon.
        ...(q.has("hacks") ? [
          { id: "h3", name: "week-report", kind: "skill", source: "personal", path: "C:/Users/me/.claude/skills/week-report/SKILL.md", server: "deck-server/try", icon: "quickhack.broadcast", argument_hint: "<период: 7d | 30d | 2026-12-01..2026-12-07>", description: "Отчёт за период: сколько сборок было, сколько длились, что повторялось." },
          { id: "h4", name: "period-totals-correction", kind: "skill", source: "project", repo_key: "atlas", repo_name: "Atlas", path: "C:/Workspace/Atlas/.claude/skills/period-totals-correction/SKILL.md", server: "deck-server/try", icon: "quickhack.analysis", argument_hint: "<начало 2026-11-01T00:00:00+03:00> <конец 2026-11-30T23:59:59+03:00> [--channel #corrections-and-follow-ups-of-the-period]", description: "Пересчитывает итоги за выбранный промежуток с учётом поправок из канала.\n\nСверяет время начала и конца каждой записи с сообщениями в канале, отмечает расхождения и готовит исправленный текст. Старый отчёт не меняется, пока вы не подтвердите новый: сначала показывается список отличий по каждой записи с ссылкой на источник." },
          { id: "h5", name: "review", kind: "command", source: "project", repo_key: "atlas", repo_name: "Atlas", path: "C:/Workspace/Atlas/.claude/commands/review.md", server: "deck-server/try", icon: "quickhack.scan" },
          { id: "h6", name: "review", kind: "command", source: "personal", path: "C:/Users/me/.claude/commands/review.md", server: "deck-server/try", icon: null },
          { id: "h7", name: "chaos", kind: "skill", source: "personal", path: "C:/Users/me/.claude/skills/chaos/SKILL.md", server: "deck-server/try", icon: "quickhack.gone" },
          { id: "h8", name: "hotfix", kind: "skill", source: "personal", path: "C:/Users/me/.claude/skills/hotfix/SKILL.md", server: "deck-server/try", icon: "quickhack.fire", description: "Fix it now." },
        ] : []),
      ] };
      case "quickhacks_set": return args.saved;
      default: throw new Error(`browser stand-in: unknown command ${cmd}`);
    }
  };
  const listen = async (event: string, cb: Listener): Promise<UnlistenFn> => {
    calls.listen[event] = (calls.listen[event] ?? 0) + 1;
    if (!listeners.has(event)) listeners.set(event, new Set());
    listeners.get(event)!.add(cb);
    return () => { listeners.get(event)?.delete(cb); };
  };
  return { invoke, listen };
})();
