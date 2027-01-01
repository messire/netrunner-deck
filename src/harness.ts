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
/** A name whose value is a secret: a key, a variable, a header, a flag. */
const SECRET_NAME = /token|secret|passw|passphrase|pwd|credential|authorization|cookie|api[-_]?key|private[-_]?key|access[-_]?key|(^|[-_.])(pat|pass|auth|key)$/i;
const isSecret = (name: string) => SECRET_NAME.test(name) || /[a-z]Key$/.test(name);
/** Every value in these is a secret until shown otherwise: the environment and the headers of MCP servers and hooks. */
const SECRET_BOX = /^(env|headers)$/i;
/** A word as a shell reads it: quoted parts belong to it, a quote that is not closed runs to the end. */
const WORD = String.raw`(?:"(?:\\[\s\S]|[^"\\])*"?|'[^']*'?|\\[\s\S]|[^\s"'\\])+`;
const ASSIGNED = new RegExp(String.raw`([\w.-]+)(?:=(${WORD}))?`, "g");
const FLAG = new RegExp(String.raw`(--?[\w.-]+)([ \t]+|\s*\\?\n\s*)(?!--)(${WORD})`, "g");
const isLogin = (flag: string, value: string) => /^(-u|--(proxy-)?user)$/.test(flag) && value.includes(":");

/** `--token x`, `-u name:x`: the word after the flag. */
function hideFlags(s: string): string {
  let out = "", at = 0;
  FLAG.lastIndex = 0;
  for (let m = FLAG.exec(s); m; m = FLAG.exec(s)) {
    const [, flag, gap, value] = m, hit = !/\w/.test(s[m.index - 1] ?? "") && (isSecret(flag) || isLogin(flag, value));
    if (hit) { out += s.slice(at, m.index) + flag + gap + HIDDEN; at = m.index + m[0].length; }
    // The word after any other flag may be a flag itself.
    FLAG.lastIndex = hit ? at : m.index + flag.length;
  }
  return out + s.slice(at);
}
const hideAssigned = (s: string): string => s.replace(ASSIGNED, (m, name: string, value?: string) => {
  // In a URL the query after a hidden value is no part of it.
  const rest = value?.startsWith(`${HIDDEN}&`) ? value.slice(HIDDEN.length) : "";
  return value === undefined ? m : `${name}=${rest ? HIDDEN + hideAssigned(rest) : isSecret(name) ? HIDDEN : hideAssigned(value)}`;
});

/** The secrets inside one string, a command or an argument: rather too much hidden than a part shown. */
const hideIn = (text: string): string => {
  let s = text.replace(/(:\/\/)[^/\s"'?#]*@/g, `$1${HIDDEN}@`).replace(/([?&]([\w.-]+)=)[^&\s"']+/g, (m, head: string, k: string) => (isSecret(k) ? head + HIDDEN : m));
  // A header to its closing quote, or to the end of the line.
  s = s.replace(/(["'])([\w-]+)(\s*:\s*)((?:\\[\s\S]|(?!\1)[^\\])+)/g, (m, q: string, k: string, gap: string) => (isSecret(k) ? q + k + gap + HIDDEN : m))
    .replace(/(^|[^\w"'-])([\w-]+)(\s*:[ \t]*)([^\n]+)/gm, (m, before: string, k: string, gap: string) => (isSecret(k) ? before + k + gap + HIDDEN : m));
  s = s.replace(/\b(Bearer\s+)[^\s"']+/gi, `$1${HIDDEN}`).replace(/\b(Basic\s+)[\w+/=-]{8,}/gi, `$1${HIDDEN}`).replace(/\b(?:sk|gh[a-z]|github_pat|glpat|xox[a-z])[-_][\w-]{10,}/g, HIDDEN);
  return hideAssigned(hideFlags(s));
};
/** The value after this argument of a list is a secret. */
const asksSecret = (before: unknown, value: unknown) => typeof before === "string" && /^--?[\w.-]+$/.test(before) && (isSecret(before) || (typeof value === "string" && isLogin(before, value)));

/**
 * A JSON configuration as the viewer may show it: hidden are the values of `env` and `headers`, of every key that names
 * a secret, and the secrets inside a command or an argument. A file without any is returned as it is written.
 */
export function hideSecrets(text: string): string {
  let data: unknown;
  try { data = JSON.parse(text); } catch { return hideLoose(text); }
  let hid = false;
  const mark = (v: string, to: string) => { if (v !== to) hid = true; return to; };
  const walk = (v: unknown, all: boolean): unknown => {
    if (typeof v === "string") return mark(v, all && v ? HIDDEN : hideIn(v));
    if (typeof v === "number" && all) { hid = true; return HIDDEN; }
    if (Array.isArray(v)) return v.map((x, i) => walk(x, all || asksSecret(v[i - 1], x)));
    if (v && typeof v === "object") return Object.fromEntries(Object.entries(v).map(([k, x]) => [mark(k, hideIn(k)), walk(x, all || SECRET_BOX.test(k) || isSecret(k))]));
    return v;
  };
  const out = walk(data, false);
  return hid ? JSON.stringify(out, null, 2) : text;
}

/** The same for what is no strict JSON (comments, a comma too many, a file cut short), keeping its text. */
function hideLoose(text: string): string {
  const parts = text.match(/\/\/[^\n]*|\/\*[\s\S]*?(?:\*\/|$)|"(?:\\[\s\S]|[^"\\\n])*"?|[{}[\],:]|\s+|[^\s"{}[\],:/]+|\//g) ?? [];
  // Where we are: what encloses it is all secret; the key that waits for its value; the argument before.
  const inside: { all: boolean }[] = [{ all: false }];
  let out = "", bare = "", word = "", key: string | null = null, before: string | null = null;
  const flush = () => { out += hideIn(bare); bare = ""; };
  const all = () => inside[inside.length - 1].all || (key !== null && (isSecret(key) || SECRET_BOX.test(key)));
  const isKey = (i: number) => { do i++; while (/^\s/.test(parts[i] ?? "")); return parts[i] === ":"; };
  for (const [i, p] of parts.entries()) {
    if (p[0] === '"') {
      flush();
      let said: string;
      try { said = JSON.parse(p) as string; } catch { said = p.replace(/^"|"$/g, "").replace(/\\(["\\/])/g, "$1"); }
      const shown = said && !isKey(i) && (all() || asksSecret(before, said)) ? HIDDEN : hideIn(said);
      out += shown === said ? p : JSON.stringify(shown);
      word = before = said;
    } else if (/^\/[/*]/.test(p) && parts[i - 1] !== ":") {
      flush();
      out += all() ? p.slice(0, 2) + HIDDEN + (p.endsWith("*/") ? "*/" : "") : p.slice(0, 2) + hideLoose(hideIn(p.slice(2)));
    } else if (p === ":") { bare += p; key = word; before = null; }
    else if (p === "{" || p === "[") { bare += p; inside.push({ all: all() }); key = before = null; }
    else if (p === "}" || p === "]") { bare += p; if (inside.length > 1) inside.pop(); key = before = null; }
    else if (p === ",") { bare += p; key = null; }
    else if (/^\s/.test(p) || p[0] === "/") bare += p;
    else { word = p.replace(/^'|'$/g, ""); bare += all() && !isKey(i) && !/^(true|false|null)$/.test(p) ? HIDDEN : p; }
  }
  flush();
  return out;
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
