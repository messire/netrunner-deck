import type { ArchiveEntry, RepoGroup } from "./api";

/**
 * ARCHIVES of the stand-in with much in it (#262), `?archive=tree`: two groups and MAIN, neighbouring repositories whose main
 * checkouts are all called `root`, linked worktrees, long names and paths, dozens of closed runs. One server holds them.
 */
const HOUR = 3_600_000;
const NAMES = ["Review the release notes", "", "Перенос настроек клиента в общий модуль", "Flaky checkout test", "Сверить отчёты за квартал", "", "Query plan of the slow report", "Rename the queue and everything that reads it, step by step"];
const SAID = [
  "find out why the nightly import runs twice and write a test that fails first",
  "Reworked the import into small steps, each with its own retry, and moved the limits into the settings so that a slow supplier no longer holds up the whole night.",
  "проверь, что происходит с корзиной, если скидка закончилась во время оплаты, и опиши все случаи в одном документе",
  "compare the two schemas and list what is missing",
  "Собрал список устаревших пакетов, обновил безопасные и оставил заметки по трём, которые требуют отдельной проверки на стенде.",
];
/** repository: its group, its worktrees as `name:runs`, `root` the main checkout. */
const REPOS: [name: string, home: string, worktrees: string[]][] = [
  ["atlas", "C:/Workspace/atlas", ["root:3", "feature/import-retries:2", "fix/midnight-rollover:1"]],
  ["atlas-console", "C:/Workspace/atlas-console", ["root:2", "feature/import-retries:3"]],
  ["atlas-docs", "C:/Workspace/atlas-docs", ["root:1"]],
  ["billing-service", "C:/Workspace/acme/platform/services/finance/billing-service", ["root:4", "feature/invoices-in-two-currencies-with-rounding-per-line:3", "refactor/ledger:2"]],
  ["payment-gateway-integration-tests-and-fixtures", "C:/Workspace/acme/platform/services/finance/payment-gateway-integration-tests-and-fixtures", ["root:2", "chore/update-fixtures:1"]],
  ["event-bus", "C:/Workspace/acme/platform/services/event-bus", ["root:2"]],
  ["alpha", "D:/Projects/alpha", ["root:3", "spike/offline-mode:2"]],
  ["alpha-mobile", "D:/Projects/alpha-mobile", ["root:2", "fix/keyboard-overlaps-the-field:2"]],
  ["каталог-товаров", "D:/Projects/Клиенты/Acme/каталог-товаров", ["root:2", "feature/поиск-по-артикулу:1"]],
  ["status-page", "D:/Projects/status-page", ["hotfix/banner:1"]],
];

export const archiveGroups: RepoGroup[] = [
  { id: "ga", name: "Atlas", repos: ["atlas", "atlas-console", "atlas-docs"], hidden: false },
  { id: "gs", name: "Services", repos: ["billing-service", "payment-gateway-integration-tests-and-fixtures", "event-bus"], hidden: false },
];

export function archiveScene(server: string): ArchiveEntry[] {
  if (server !== "herdr") return [];
  const now = Date.now(), out: ArchiveEntry[] = [];
  for (const [repo, home, worktrees] of REPOS) for (const w of worktrees) {
    const [name, runs] = w.split(":"), linked = name !== "root", cwd = linked ? `${home}.worktrees/${name}` : home;
    for (let i = 0; i < Number(runs); i++) {
      const n = out.length, state = (["none", "ready", "none", "none", "ready", "pending", "none", "failed"] as const)[n % 8], id = ((n + 17) * 2654435761 % 4294967296).toString(16).padStart(8, "0");
      out.push({
        id, source: "claude", label: repo, repo_name: repo, repo_root: home, branch: linked ? name : "main", cwd, linked_worktree: linked, server,
        sessions: Array.from({ length: 1 + (n % 3 === 1 ? 2 : 0) }, (_, k) => ({ tab_label: k ? "" : NAMES[n % NAMES.length], agent: "claude", session_id: k ? `${id}-${k}` : id, cwd, resumable: k < 2 })),
        last_active_ms: now - (n * 7 + 1) * HOUR, prompt: SAID[n % SAID.length], prompts: 1 + n, summary: state === "ready" ? SAID[n % SAID.length] : null, summary_state: state, summary_error: state === "failed" ? "the limit is used up" : null,
        status: n % 9 === 4 ? "restored" : "closed", restored_workspace_id: n % 9 === 4 ? `w${n}` : null,
      });
    }
  }
  return out;
}
