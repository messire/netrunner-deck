/**
 * `?orchestra=runs` (#257–#259): RUNS at the size of a working day. Nine repositories with many branches and long names, a MAIN with
 * 60 runs (57 at work, 3 standing by), one with 16 in every state and a run under a run, and two MAINs that are called the same.
 * Invented names only.
 */

type Any = any;

const REPOS: [string, string[]][] = [
  ["atlas", ["main", "feat/streaming-importer", "fix/calendar-week-boundaries-after-the-time-change"]],
  ["alpha-platform-gateway-and-billing", ["main", "release/2026.12-long-term-support", "feat/invoices"]],
  ["orion", ["main"]],
  ["borealis", ["main", "fix/retry"]],
  ["каталог-товаров", ["main", "feat/поиск-по-артикулу-и-названию"]],
  ["delta", ["main", "chore/deps"]],
  ["kestrel", ["main"]],
  ["lumen", ["main", "feat/dark-mode"]],
  ["meridian", ["main"]],
];
const JOBS = ["Importer", "Проверка границ периода", "Review", "Build", "Migration of the old archive format", "Docs", "Bench", "Поиск дублей"];

/** `gone`: the first MAIN is closed, its workers stay. */
export function runsScene(trial: Any, gone = false) {
  const roles: Any[] = [];
  const left: Record<string, number> = {};
  const spaces = REPOS.flatMap(([repo, branches]) => branches.map((branch) => {
    const id = `w${trial.workspaces.length + 1}`;
    trial.workspaces.push({ workspace_id: id, number: trial.workspaces.length + 1, label: branch, focused: false, pane_count: 0, tab_count: 0, active_tab_id: "", agent_status: "idle",
      worktree: { repo_key: repo, repo_name: repo, branch, is_linked_worktree: branch !== "main", checkout_path: `/home/me/work/${repo}${branch === "main" ? "" : `-${branch.replace(/\W+/g, "-")}`}` } });
    return id;
  }));
  const chat = (label: string, status: string, ws: string, role: Any = {}) => {
    const n = (left[ws] = (left[ws] ?? 0) + 1), id = `${ws}:p${n}`, at = { workspace_id: ws, tab_id: `${ws}:t${n}`, focused: false };
    const cwd = trial.workspaces.find((w: Any) => w.workspace_id === ws).worktree.checkout_path;
    trial.tabs.push({ ...at, number: n, label, pane_count: 1, agent_status: status });
    trial.panes.push({ ...at, pane_id: id, terminal_id: `r-${id}`, cwd, agent: "deck-claude", agent_status: status });
    trial.agents.push({ ...at, pane_id: id, terminal_id: `r-${id}`, agent: "deck-claude", agent_status: status });
    roles.push({ pane_id: id, main: false, ...role });
    return id;
  };
  const main = (label: string, ws: string) => chat(label, "idle", ws, { main: true });
  // w2:p1, w2:p2: the two that share a name; w5:p1: the small one; w8:p1: the big one.
  const first = main("BUILD KEEPER", spaces[0]), second = main("BUILD KEEPER", spaces[0]), small = main("Локальные проверки", spaces[3]), big = main("RELEASE TRAIN 2026.12", spaces[6]);
  const a = chat("Importer", "working", spaces[1], { started_by: first });
  chat("Probe of the importer", "idle", spaces[1], { started_by: a });
  chat("Importer", "idle", spaces[2], { started_by: second });
  chat("Границы недели и перевод часов: проверить все пояса", "working", spaces[2], { started_by: second });
  const mixed: [string, Any?][] = [["working"], ["idle"], ["blocked"], ["idle", { failed: true }], ["done"], ["working"], ["unknown"], ["idle"], ["working"], ["working"], ["blocked"], ["idle"], ["working"], ["idle"], ["working"], ["idle", { failed: true }]];
  mixed.forEach(([st, more], i) => chat(`${JOBS[i % JOBS.length]} ${i + 1}`, st, spaces[3 + (i % 3)], { started_by: small, ...more }));
  for (let i = 0; i < 60; i++) chat(`${JOBS[i % JOBS.length]} ${i + 1}`, [13, 31, 50].includes(i) ? "idle" : "working", spaces[6 + (i % (spaces.length - 6))], { started_by: big });
  for (const [label, st] of [["Scratch", "idle"], ["Заметки к выпуску", "working"]]) chat(label, st, spaces[0]);
  trial.roles = roles;
  if (gone) for (const k of ["tabs", "panes", "agents", "roles"]) trial[k] = trial[k].filter((x: Any) => (x.pane_id ?? x.tab_id.replace(":t", ":p")) !== first);
}
