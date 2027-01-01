import type { ArchiveEntry, HarnessRepo, HarnessItem, RepoGroup } from "./api";
import { placement } from "./archive-tree";
import { LEXICON_IDS, activeLexicon, cached, live } from "./lexicon";
import { wordingFor } from "./lexicon/copy";

/** A repository as the harness scan wants it: key (lowercased name), name, checkout root. */
export interface RepoRef { key: string; name: string; root: string }

/**
 * The repositories the archive knows, with the root checkout path when one is
 * known (a root session's cwd, or `repo_root` of a linked worktree). Repos
 * known only through worktree paths without `repo_root` have no root and are
 * left out — the harness lives in the main checkout. Newest activity first.
 */
export function harnessRepos(entries: ArchiveEntry[]): RepoRef[] {
  const seen = new Map<string, { ref: RepoRef; last: number; viaRoot: boolean }>();
  for (const e of entries) {
    const p = placement(e);
    const root = p.root ? p.path : e.repo_root ? e.repo_root.replace(/^\\\\\?\\/, "").replace(/[\\/]+/g, "/").replace(/\/$/, "") : null;
    if (!root) continue;
    const have = seen.get(p.repoKey);
    const last = e.last_active_ms ?? 0;
    if (!have || (p.root && !have.viaRoot) || (p.root === have.viaRoot && last > have.last)) {
      seen.set(p.repoKey, { ref: { key: p.repoKey, name: p.repo, root }, last: Math.max(last, have?.last ?? 0), viaRoot: p.root || !!have?.viaRoot });
    } else if (last > have.last) have.last = last;
  }
  return [...seen.values()].sort((a, b) => b.last - a.last).map((x) => x.ref);
}

export interface HarnessSection { group: RepoGroup | null; repos: HarnessRepo[] }

/** Personal is never grouped and always first; the rest follow the archive's groups (main first). */
export function sectionHarness(repos: HarnessRepo[], groups: RepoGroup[]): { personal: HarnessRepo | null; sections: HarnessSection[] } {
  const personal = repos.find((r) => r.personal) ?? null;
  const owner = new Map<string, RepoGroup>();
  for (const g of groups) for (const r of g.repos) if (!owner.has(r.toLowerCase())) owner.set(r.toLowerCase(), g);
  const main: HarnessSection = { group: null, repos: [] };
  const byId = new Map<string, HarnessSection>(groups.map((g) => [g.id, { group: g, repos: [] }]));
  for (const r of repos) {
    if (r.personal) continue;
    const g = owner.get(r.key);
    (g ? byId.get(g.id)! : main).repos.push(r);
  }
  return { personal, sections: [main, ...groups.map((g) => byId.get(g.id)!)] };
}

/** One set's kind labels, built once per set. */
const kindLabels = cached((id): Readonly<Record<string, string>> => {
  const { kinds } = wordingFor(id).loadout;
  return {
    claude_md: kinds.instructions, settings: kinds.settings, skill: kinds.skills, agent: kinds.daemons, command: kinds.commands, rule: kinds.rules, mcp: kinds.mcp, hook: kinds.hooks,
  };
});
/** In the active lexicon: read on use, never kept. */
export const KIND_LABEL: Readonly<Record<string, string>> = live(() => kindLabels(activeLexicon()));
/** A kind's label in the active set; read it where it is shown, not into a kept row. */
export const kindLabel = (kind: string) => KIND_LABEL[kind] ?? kind.toUpperCase();
const KIND_ORDER = ["claude_md", "settings", "mcp", "skill", "agent", "command", "rule", "hook"];

/**
 * Items of one repo by kind, in a fixed order, kinds without items omitted; inside a kind by first tag, then name.
 * No label in the groups: a lexicon switch must not make new groups (`kindLabel` where shown).
 */
export function byKind(items: HarnessItem[]): { kind: string; items: HarnessItem[] }[] {
  const m = new Map<string, HarnessItem[]>();
  for (const i of items) (m.get(i.kind) ?? m.set(i.kind, []).get(i.kind)!).push(i);
  const order = (i: HarnessItem) => (i.tags[0] ?? "\uffff") + "\u0000" + i.name.toLowerCase();
  return KIND_ORDER.filter((k) => m.has(k)).map((k) => ({ kind: k, items: [...m.get(k)!].sort((a, b) => order(a).localeCompare(order(b))) }));
}

export type KindGroup = ReturnType<typeof byKind>[number];
/** What the agent is told and how it is set up stand over the area, what it can do under it; two columns each. */
const SETUP = [["claude_md", "rule"], ["settings", "mcp"]], ABLE = [["skill"], ["agent", "command", "hook"]];

/**
 * The files of an area as its equipment (#240): two halves of up to two columns, without the empty ones.
 * `stacked`: one column is so much longer than the other that the room beside it would stay empty, so the
 * groups stand one under another and share the whole width.
 */
export function equipment(items: HarnessItem[]): Record<"setup" | "skills", { columns: KindGroup[][]; stacked: boolean }> {
  const groups = byKind(items);
  const half = (kinds: string[][]) => {
    const columns = kinds.map((k) => k.flatMap((x) => groups.filter((g) => g.kind === x))).filter((c) => c.length);
    const rows = columns.map((c) => c.reduce((n, g) => n + g.items.length + 1, 0));
    return { columns, stacked: rows.length > 1 && Math.max(...rows) > 2 * Math.min(...rows) + 4 };
  };
  return { setup: half(SETUP), skills: half(ABLE) };
}

const HIDDEN = "••••••";
const SECRET_KEY = /token|secret|passw|api[-_]?key|private[-_]?key|credential|authorization|cookie/i;
/** Every value in these is a secret until shown otherwise: the environment and the headers of MCP servers and hooks. */
const SECRET_BOX = /^(env|headers)$/i;
/** `--api-key=x`, and a URL's password or key. */
const hideIn = (s: string) => s.replace(/^(--?[\w-]+)=(.+)$/, (m, k) => (SECRET_KEY.test(k) ? `${k}=${HIDDEN}` : m))
  .replace(/(:\/\/)[^/@\s]+@/g, `$1${HIDDEN}@`).replace(/([?&]([\w-]+)=)[^&\s"]+/g, (m, head, k) => (SECRET_KEY.test(k) || /^key$/i.test(k) ? head + HIDDEN : m));

/**
 * A JSON configuration as the viewer may show it: the values of `env` and `headers` and of every key that names
 * a secret are hidden. A file without any is returned as it is written; one that is no JSON is searched line by line.
 */
export function hideSecrets(text: string): string {
  let hid = false;
  const mark = (v: string, to: string) => { if (v !== to) hid = true; return to; };
  const walk = (v: unknown, all: boolean): unknown => {
    if (typeof v === "string") return mark(v, all && v ? HIDDEN : hideIn(v));
    if (typeof v === "number" && all) { hid = true; return HIDDEN; }
    if (Array.isArray(v)) return v.map((x, i) => walk(x, all || (typeof v[i - 1] === "string" && /^--?[\w-]+$/.test(v[i - 1]) && SECRET_KEY.test(v[i - 1]))));
    if (v && typeof v === "object") return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, walk(x, all || SECRET_BOX.test(k) || SECRET_KEY.test(k))]));
    return v;
  };
  try {
    const out = walk(JSON.parse(text), false);
    return hid ? JSON.stringify(out, null, 2) : text;
  } catch {
    // Comments, a file cut short: the structure is not known, so every name in capitals (a variable) is hidden too.
    return text.replace(/("([^"\n]+)"\s*:\s*)"(?:[^"\\\n]|\\.)*"?/g, (m, head, k) => (SECRET_KEY.test(k) || /^[A-Z][A-Z0-9_]+$/.test(k) ? `${head}"${HIDDEN}"` : m));
  }
}

/** Tags used across a repo's items with their counts, most used first. */
export function tagCounts(items: HarnessItem[]): { tag: string; n: number }[] {
  const m = new Map<string, number>();
  for (const i of items) for (const t of i.tags) m.set(t, (m.get(t) ?? 0) + 1);
  return [...m.entries()].map(([tag, n]) => ({ tag, n })).sort((a, b) => b.n - a.n || a.tag.localeCompare(b.tag));
}

/** Items CLASSIFY would still tag (markdown instructions without tags). */
export const untagged = (items: HarnessItem[]) => items.filter((i) => ["skill", "agent", "command", "rule"].includes(i.kind) && /\.md$/i.test(i.path) && !i.tags.length).length;

/**
 * Filter repos (and their items): `query` words match repo name, item name,
 * kind or description (never tags); `tags` (selected chips) keep items that
 * carry any of them. A repo whose name matches keeps all its items, still
 * narrowed by the selected tags.
 */
export function matchHarness(repos: HarnessRepo[], query: string, tags: ReadonlySet<string> = new Set()): HarnessRepo[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (!words.length && !tags.size) return repos;
  const tagged = (i: HarnessItem) => !tags.size || i.tags.some((t) => tags.has(t));
  // Every set's kind label finds it, so the result does not depend on (or follow) the active set.
  const hay = (i: HarnessItem) => `${i.kind} ${LEXICON_IDS.map((id) => kindLabels(id)[i.kind] ?? "").join(" ")} ${i.name} ${i.description ?? ""}`.toLowerCase();
  return repos
    .map((r) => {
      const repoHit = words.every((w) => r.name.toLowerCase().includes(w));
      const items = r.items.filter((i) => tagged(i) && (repoHit || words.every((w) => hay(i).includes(w))));
      return (repoHit && !tags.size) || items.length ? { ...r, items } : null;
    })
    .filter((r): r is HarnessRepo => r !== null);
}

/**
 * A markdown file's YAML frontmatter, split off for the viewer's metadata
 * block: `fields` are its top-level `key: value` lines (a nested or
 * continued line joins the field above it), `body` is the rest of the file.
 * Without a leading `---` block, or if it is never closed, all is body.
 */
export function splitFrontmatter(text: string): { fields: { key: string; value: string }[]; body: string } {
  const m = /^﻿?---[ \t]*\r?\n([\s\S]*?)\r?\n---[ \t]*(?:\r?\n|$)/.exec(text);
  if (!m) return { fields: [], body: text };
  const fields: { key: string; value: string }[] = [];
  for (const line of m[1].split(/\r?\n/)) {
    const kv = /^([A-Za-z0-9_.-]+)\s*:\s?(.*)$/.exec(line);
    if (kv) fields.push({ key: kv[1], value: kv[2].trim() });
    else if (line.trim() && fields.length) {
      const f = fields[fields.length - 1];
      f.value = f.value ? `${f.value}\n${line.trim()}` : line.trim();
    }
  }
  return { fields, body: text.slice(m[0].length) };
}
