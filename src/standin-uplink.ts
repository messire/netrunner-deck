/**
 * The browser stand-in's pull log (src/tauri.ts), `?uplink=many`: sixteen pulls on two nodes, several of one
 * branch, one that brought nothing, one of twenty commits, long names in both languages. REFRESH finds a new
 * one each time (with `xfer=1`, whose node has checkouts), above the rest; removing and seeing are kept.
 */
import type { Update, UplinkCommit } from "./api";

const A = "deck-server/try", B = "herdr";
const MIN = 60_000, DAY = 86_400_000;
const TITLES = [
  "feat(ledger): settlement reports are reconciled across every connected environment before they are sent",
  "fix: отчёт по квартальной сверке больше не теряет строки с нулевой суммой",
  "refactor(storage): one table for what was three, with the old names kept as views until the next release",
  "chore: dependencies",
  "Миграция базы данных платежей на новую схему хранения без остановки обслуживания",
  "fix(ui): a long name ends in an ellipsis",
  "test: the slow path is covered",
  "docs: how to bring a node back after its disk was full",
];
const WHO = ["octo", "ada", "someone-with-a-very-long-name", "Мария Константинопольская"];
const sha = (n: number) => ((n * 2654435761) >>> 0).toString(16).padStart(8, "0");

type Pull = [node: string, repo: string, branch: string, commits: number, seen?: boolean];
const PULLS: Pull[] = [
  [A, "atlas", "main", 3, false], [A, "atlas", "main", 2, false], [B, "payments-reconciliation-service", "feature/quarterly-settlement-across-environments", 4, false],
  [A, "alpha-console", "release/2026.12", 5], [A, "atlas", "main", 0], [B, "документация-платформы", "черновик/описание-развёртывания-узлов", 2],
  [A, "acme-infrastructure-modules-and-shared-pipelines", "main", 20], [B, "atlas", "main", 1], [A, "atlas", "feat/clone", 3],
  [B, "alpha-console", "main", 2], [A, "alpha-mobile", "main", 4], [A, "acme-design-tokens", "next", 1],
  [B, "payments-reconciliation-service", "main", 6], [A, "alpha-console", "release/2026.12", 2], [B, "alpha-mobile", "main", 3], [A, "atlas", "main", 4],
];

export function uplinkScene(kind: string | null) {
  if (!kind) return null;
  const now = Date.now();
  const pull = ([node, repo, branch, n, seen = true]: Pull, i: number, at: number): Update => ({
    id: `p${i}`, repo, branch, path: node === A ? `C:/Workspace/${repo}${branch === "main" ? "" : `.wt/${branch.split("/").pop()}`}` : `/home/dev/work/${repo}`,
    from: sha(i * 97 + 3).slice(0, 7), to: sha(i * 97 + 4).slice(0, 7), at_ms: at, seen, server: node,
    commits: Array.from({ length: n }, (_, k): UplinkCommit => {
      const pr = (i + k) % 3 === 2 ? null : 300 - i * 9 - k;
      return { sha: sha(i * 97 + k + 5), title: TITLES[(i * 3 + k) % TITLES.length], pr, url: pr ? `https://example.invalid/pull/${pr}` : null, author: WHO[(i + k) % WHO.length], at_ms: at - (k + 1) * 47 * MIN };
    }),
  });
  let log = PULLS.map((x, i) => pull(x, i, now - 5 * MIN - Math.floor(i * i * 0.11 * DAY)));
  let found = PULLS.length;
  return (cmd: string, args: { id?: string; server?: string } | undefined): unknown => {
    switch (cmd) {
      case "uplink_list": break;
      case "uplink_seen": log = log.map((u) => ({ ...u, seen: true })); break;
      case "uplink_remove": log = log.filter((u) => u.id !== args?.id); break;
      case "uplink_scan": if (args?.server === A) log = [pull([A, "atlas", "main", 2, false], found++, Date.now()), ...log]; return 1;
      default: return undefined;
    }
    return { updates: log.map((u) => ({ ...u })) };
  };
}
