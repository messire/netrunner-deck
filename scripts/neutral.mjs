#!/usr/bin/env node
// Looks for private data before it is published: shapes (rules below) and names (a private list that
// lives outside the repository). A match is never printed, only where it is, and for a name only on demand.
//
//   node scripts/neutral.mjs [--rev REV] [--files F...] [--words FILE] [--where]
//
// Reads the working tree (or the tree of REV) and, of the commits that are not published yet, the messages,
// file names and added lines. --files reads only the given files (exported issues, a commit message).
// The list: --words, else DECK_NEUTRAL_WORDS, else ~/.config/netrunner-deck/neutral-words.txt. In GitHub Actions
// it is NEUTRAL_WORDS, one line of base64, and the only thing said about names is pass, fail or incomplete.
// Exit: 0 nothing found (an "OPEN" line says what was not checked), 1 found, 2 the check could not be done.
import { spawnSync } from "node:child_process";
import { existsSync, lstatSync, readFileSync, readlinkSync, realpathSync } from "node:fs";
import { homedir } from "node:os";
import { basename, isAbsolute, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

// Commits up to here were published before this check existed; their messages are the owner's decision (#130).
const BASELINE = "f27f1182b9af369da5c5327b4650db4231320dd6";
const PUBLISHED = ["refs/remotes/origin/stage", "refs/remotes/origin/main"];
const LEFT_OUT = /^server\/vendor\/|(^|\/)(package-lock\.json|Cargo\.lock)$/;
const PICTURE = /\.(png|jpe?g|webp|gif|ico|icns|blp)$/i;

// Names that example paths use here.
const HOMES = new Set(["me", "you", "user", "u", "a", "o", "x", "dev", "test", "someone", "builder", "reporter", "runner", "example", "herdr", "redacted", "has"]);
const NEUTRAL_MAIL = /^(git|noreply)@|@([a-z0-9-]+\.)*(example(\.(com|org|net))?|invalid|test|localhost|github\.com|users\.noreply\.github\.com)$/i;
// `name@2x.png`, `unit@1.service`, `a@b.sock` are files.
const FILE_END = /\.(png|jpe?g|webp|svg|sock|service|[cm]?[jt]sx?)$/i;

export const RULES = [
  { name: "home path", re: /(?:(?<![\w.-])\/home|\/Users|[a-z]:[\\/]+users)[\\/]+([a-z0-9_][\w.-]*)/gi, ok: (m) => HOMES.has(m[1].toLowerCase()) || /^\/users/.test(m[0]) },
  { name: "e-mail address", re: /[a-z0-9._%+-]+@(?:[a-z0-9-]+\.)+[a-z]{2,}(?![\w-])/gi, ok: (m) => NEUTRAL_MAIL.test(m[0]) || FILE_END.test(m[0]) },
  { name: "private address", re: /(?<![\d.])(?:10\.\d{1,3}|192\.168|172\.(?:1[6-9]|2\d|3[01])|100\.(?:6[4-9]|[7-9]\d|1[01]\d|12[0-7]))\.\d{1,3}\.\d{1,3}(?!\.?\d)/g },
  { name: "chat link", re: /claude\.ai\/(?:code|chat|share)\/[\w-]+/gi },
  { name: "tracker or Slack link", re: /(?:[\w-]+\.slack\.com\/(?:archives|services|team)|app\.slack\.com\/client|[\w-]+\.atlassian\.net|app\.clickup\.com|linear\.app|[\w-]+\.youtrack\.cloud|app\.asana\.com)\/\w+/gi },
];

// [path, rule, reason]
export const EXCEPTIONS = [
  ["tools/sync-bench/link.py", "private address", "the bench's own network namespace"],
  ["tools/sync-bench/run.sh", "private address", "the bench's own network namespace"],
  ["src/fonts/OFL.txt", "e-mail address", "the font's licence"],
  ["src/lexicon/lexicon.test.ts", "e-mail address", "made-up one-letter addresses"],
  ["server/crates/deck-constructs/src/secrets.rs", "tracker or Slack link", "a made-up webhook that the test hides"],
  ["server/src/detect/mod.rs", "home path", "Herdr's own test"],
  ["server/src/persist/snapshot.rs", "home path", "Herdr's own test"],
  ["server/src/platform/macos.rs", "home path", "Herdr's own test"],
];

class Stop extends Error {}
const nfc = (s) => s.normalize("NFC");

/** An entry per line, `# ` starts a comment, `entry => path` lets the entry stand in that one file. */
export function readWords(text) {
  const entries = new Map(), short = [];
  nfc(text).replace(/^\uFEFF/, "").split(/\r?\n/).forEach((raw, i) => {
    const line = raw.trim();
    if (!line || line === "#" || line.startsWith("# ")) return;
    const [, word, path] = /^(.*?)(?:\s+=>\s*(.*))?$/.exec(line);
    const parts = word.split(/[-_./\\\s]+/).filter(Boolean);
    if (parts.join("").length < 4 || path === "") { short.push(i + 1); return; }
    const key = parts.join(" ").toLowerCase();
    if (!entries.has(key)) {
      const body = parts.map((p) => p.replace(/[\\^$.*+?()[\]{}|/]/g, "\\$&")).join("[-_./\\\\\\s]+");
      const edge = /[\p{L}\p{N}]/u;
      const source = (edge.test(parts[0][0]) ? "(?<![\\p{L}\\p{N}])" : "") + body + (edge.test(parts.at(-1).at(-1)) ? "(?![\\p{L}\\p{N}])" : "");
      entries.set(key, { source, re: new RegExp(source, "giu"), paths: new Set() });
    }
    if (path) entries.get(key).paths.add(path.replaceAll("\\", "/"));
  });
  const list = [...entries.values()];
  return { list, short, any: list.length ? new RegExp(list.map((e) => e.source).join("|"), "iu") : null };
}

function git(args, opts = {}) {
  const r = spawnSync("git", ["-c", "core.quotepath=off", "-c", "log.showRoot=true", "-c", "log.showSignature=false", ...args], { maxBuffer: 2 ** 30, windowsHide: true, ...opts });
  if (r.error || r.status !== 0) {
    if (opts.maybe) return null;
    throw new Stop(`git ${args[0]} failed`);
  }
  return r.stdout;
}
const lines = (buf, by = "\0") => buf.toString("utf8").split(by).filter(Boolean);
const commitOf = (ref) => git(["rev-parse", "--verify", "--quiet", "--end-of-options", `${ref}^{commit}`], { maybe: true })?.toString().trim() || null;

/** Files as { path, at, data }: of the working tree, or of a commit. */
function* treeFiles(rev, root) {
  if (!rev) {
    let n = 0;
    for (const path of new Set(lines(git(["ls-files", "-z", "-co", "--exclude-standard"], { cwd: root })))) {
      n++;
      const file = join(root, path);
      const stat = lstatSync(file, { throwIfNoEntry: false });
      if (stat?.isSymbolicLink()) yield { path, n, data: Buffer.from(readlinkSync(file)) };
      else if (stat?.isFile()) yield { path, n, data: LEFT_OUT.test(path) || PICTURE.test(path) ? null : readFileSync(file) };
    }
    return;
  }
  const rows = lines(git(["ls-tree", "-r", "-z", "--full-tree", rev])).map((l) => /^\d+ (\w+) (\w+)\t([\s\S]*)$/.exec(l));
  const read = rows.filter((r) => r[1] === "blob" && !LEFT_OUT.test(r[3]) && !PICTURE.test(r[3]));
  const out = read.length ? git(["cat-file", "--batch"], { input: read.map((r) => r[2]).join("\n") + "\n" }) : Buffer.alloc(0);
  const data = new Map();
  let at = 0;
  for (const r of read) {
    const end = out.indexOf(10, at), size = Number(out.toString("latin1", at, end).split(" ")[2]);
    data.set(r, out.subarray(end + 1, end + 1 + size));
    at = end + size + 2;
  }
  for (const [i, r] of rows.entries()) yield { path: r[3], n: i + 1, data: data.get(r) ?? null };
}

function unquote(s) {
  if (!s.startsWith('"')) return s;
  const plain = { n: 10, t: 9, r: 13, a: 7, b: 8, f: 12, v: 11 };
  const bytes = [];
  for (const m of s.slice(1, -1).matchAll(/\\([0-7]{3})|\\(.)|([^\\]+)/gs)) {
    if (m[1]) bytes.push(parseInt(m[1], 8));
    else if (m[2]) bytes.push(plain[m[2]] ?? m[2].charCodeAt(0));
    else bytes.push(...Buffer.from(m[3]));
  }
  return Buffer.from(bytes).toString("utf8");
}

/** What commits add: { commit, path, isNew, hunks: [{ line, text }] }. Of a merge only the lines that no parent has. */
export function* readPatch(text) {
  let commit = null, file = null, parents = 1, inHunk = false, line = 0, run = null;
  for (const l of text.split("\n")) {
    const head = /^commit ([0-9a-f]{40,64})$/.exec(l);
    if (head || l.startsWith("diff --")) {
      if (file) yield file;
      file = null; inHunk = false; run = null;
      if (head) { commit = head[1]; continue; }
      const git2 = l.startsWith("diff --git ") ? l.slice(11) : null;
      const half = git2 === null ? l.replace(/^diff --\w+ /, "") : git2.slice(0, (git2.length - 1) / 2);
      const path = unquote(half);
      file = { commit, path: git2 === null ? path : path.slice(2), gone: false, hunks: [] };
    } else if (!file) continue;
    else if (l.startsWith("@@")) {
      parents = /^@+/.exec(l)[0].length - 1;
      line = Number(/\+(\d+)/.exec(l)[1]); inHunk = true; run = null;
    } else if (!inHunk) { if (l.startsWith("deleted file mode")) file.gone = true; }
    else if (l.startsWith("\\")) continue;
    else {
      const marks = l.slice(0, parents);
      if (marks === "+".repeat(parents)) {
        if (!run) file.hunks.push(run = { line, text: "" });
        run.text += l.slice(parents) + "\n";
      } else run = null;
      if (!marks.includes("-")) line++;
    }
  }
  if (file) yield file;
}

function main(argv, env) {
  const ci = env.GITHUB_ACTIONS === "true";
  let rev = null, wordsFile = null, where = false, files = null;
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    const value = () => { const v = argv[++i]; if (!v || v.startsWith("--")) throw new Stop(`${a} needs a value`); return v; };
    if (a === "--rev") rev = value();
    else if (a === "--words") wordsFile = value();
    else if (a === "--where") where = true;
    else if (a === "--files") { files = []; while (argv[i + 1] && !argv[i + 1].startsWith("--")) files.push(argv[++i]); if (!files.length) throw new Stop("--files needs a file"); }
    else throw new Stop("unknown option; see the head of scripts/neutral.mjs");
  }
  if (ci && where) throw new Stop("--where is not for CI: its log is public");
  if (rev && files) throw new Stop("--rev and --files do not go together");

  const root = git(["rev-parse", "--show-toplevel"]).toString().trim();
  const open = [];
  const words = ci ? wordsOfSecret(env) : wordsOfFile(wordsFile, env, root);
  if (words?.short.length) throw new Stop(ci ? "the list has entries that cannot be used" : `the list has entries under 4 characters or without a path, lines ${words.short.join(", ")}`);
  const names = words?.list.length ? words : null;

  const shapes = [], named = [], usedExemptions = new Set(), seenPaths = new Set();
  const nameHit = (text, path) => {
    if (!names) return [];
    const t = nfc(text), at = [];
    if (!names.any.test(t)) return at;
    for (const e of names.list) {
      const hits = [...t.matchAll(e.re)].map((m) => m.index);
      if (hits.length && path !== null && e.paths.has(path)) usedExemptions.add(`${names.list.indexOf(e)} ${path}`);
      else at.push(...hits.map((i) => t.slice(0, i).split("\n").length - 1));
    }
    return at;
  };
  const shapeHits = (text, path) => RULES.flatMap((r) => EXCEPTIONS.some((x) => x[0] === path && x[1] === r.name) ? []
    : [...text.matchAll(r.re)].filter((m) => !r.ok?.(m)).map((m) => [text.slice(0, m.index).split("\n").length - 1, r.name]));
  // The label of a place must not carry a match itself.
  const label = (path, n) => nameHit(path, null).length || shapeHits(path, null).length ? `a file whose name is not shown${n && !ci ? `, number ${n} of the list` : ""}` : path;
  const look = (text, path, place, first = 1) => {
    for (const [l, rule] of shapeHits(text, path)) shapes.push(`${place}:${first + l} ${rule}`);
    for (const l of nameHit(text, path)) named.push(`${place}:${first + l}`);
  };
  const lookName = (path, place) => {
    for (const [, rule] of shapeHits(path, path)) shapes.push(`${place} (its name) ${rule}`);
    for (const _ of nameHit(path, path)) named.push(`${place} (its name)`);
  };

  let read = 0, pictures = 0, binary = 0, commits = 0;
  const lookFile = ({ path, n, data }) => {
    seenPaths.add(path);
    if (LEFT_OUT.test(path)) return;
    const place = label(path, n);
    lookName(path, place);
    if (PICTURE.test(path)) { pictures++; return; }
    if (!data) return;
    if (data.subarray(0, 8000).includes(0)) { binary++; return; }
    read++;
    look(data.toString("utf8"), path, place);
  };

  if (files) {
    for (const [i, f] of files.entries()) {
      let data;
      try { data = readFileSync(f); } catch { throw new Stop(`file ${i + 1} after --files cannot be read`); }
      // Outside the repository only the name counts: the folders are the machine's own.
      const inside = relative(root, resolve(f)).replaceAll("\\", "/");
      lookFile({ path: inside.startsWith("..") || isAbsolute(inside) ? basename(f) : inside, n: i + 1, data });
    }
  } else {
    const tip = commitOf(rev ?? "HEAD");
    if (rev && !tip) throw new Stop("--rev names no commit here");
    for (const f of treeFiles(rev && tip, root)) lookFile(f);

    const event = ci ? eventOf(env) : { texts: [] };
    for (const [place, text] of event.texts) look(text, null, place);
    if (!ci && !rev) {
      const branch = git(["symbolic-ref", "--short", "--quiet", "HEAD"], { maybe: true })?.toString().trim();
      if (branch) look(branch, null, "the branch name");
    }
    if (tip && !event.treeOnly) {
      if (git(["rev-parse", "--is-shallow-repository"]).toString().trim() === "true") throw new Stop("the clone is shallow, its commits cannot be read (fetch-depth: 0)");
      const before = event.before && commitOf(event.before);
      // After a push to stage origin/stage is already the new tip.
      const known = event.push ? [before, "refs/remotes/origin/main", BASELINE] : [...PUBLISHED, BASELINE];
      const not = known.filter((r) => r && commitOf(r));
      if (!event.push && !commitOf(PUBLISHED[0])) open.push("origin/stage is not here (git fetch); every commit after the known ones was read");
      const range = [tip, "--not", ...not];
      const log = lines(git(["log", "--format=%H%n%B%x00", ...range, "--"]));
      for (const entry of log) {
        const [, id, body] = /^\n?([0-9a-f]+)\n?([\s\S]*)$/.exec(entry) ?? [];
        if (!id) continue;
        commits++;
        look(body, null, `commit ${id.slice(0, 9)}, message`);
      }
      const patch = git(["log", "--cc", "-p", "--format=commit %H", "--no-color", "--no-ext-diff", "--no-textconv", "--no-renames", "--src-prefix=a/", "--dst-prefix=b/", ...range, "--"], { cwd: root });
      for (const f of readPatch(patch.toString("utf8"))) {
        if (f.gone || LEFT_OUT.test(f.path)) continue;
        const place = `commit ${f.commit.slice(0, 9)}, ${label(f.path)}`;
        lookName(f.path, place);
        for (const h of f.hunks) look(h.text, f.path, place, h.line);
      }
    }
  }

  const say = (s) => console.log(s);
  say(`neutral: ${read} files, ${commits} new commits read`);
  if (pictures) say(`pictures: ${pictures} were not read, look at them`);
  if (binary) say(`other binary files: ${binary} were not read`);
  for (const o of open) say(`OPEN: ${o}`);
  for (const s of new Set(shapes)) say(s);
  say(`shapes: ${shapes.length ? "fail" : "pass"}`);
  let missing = false;
  if (ci) {
    say(`names: ${!names ? "incomplete" : named.length ? "fail" : "pass"}`);
    if (!names) {
      missing = env.NEUTRAL_EXPECTED === "1" && !fromFork(env);
      say(`::${missing ? "error" : "warning"}::The check is incomplete: the list of private names is not available here.`);
    }
  } else if (!names) say("OPEN: names are not checked, there is no list of private names");
  else {
    say(`names: ${named.length ? `fail, ${named.length} matches${where ? "" : " (--where shows the places)"}` : "pass"}`);
    if (where) for (const n of new Set(named)) say(`  ${n}`);
    if (usedExemptions.size) say(`exemptions used: ${usedExemptions.size}`);
    const stale = files ? 0 : new Set(names.list.flatMap((e) => [...e.paths]).filter((p) => !seenPaths.has(p))).size;
    if (stale) say(`exemptions for files that are not here: ${stale}`);
  }
  if (shapes.length || named.length) return 1;
  if (missing) return 2;
  say(names ? "No known pattern and no listed name was found." : "No known pattern was found.");
  return 0;
}

function wordsOfFile(given, env, root) {
  const chosen = given ?? (env.DECK_NEUTRAL_WORDS || null);
  const file = resolve(chosen ?? join(homedir(), ".config", "netrunner-deck", "neutral-words.txt"));
  if (!existsSync(file)) { if (chosen) throw new Stop("the list of private names cannot be read"); return null; }
  // `native`: on Windows only that one turns a short name (RUNNER~1) into the long one git tells.
  const inside = relative(realpathSync.native(root), realpathSync.native(file));
  if (!inside.startsWith("..") && !isAbsolute(inside)) throw new Stop("the list of private names lies inside the repository; move it out");
  try { return readWords(readFileSync(file, "utf8")); } catch { throw new Stop("the list of private names cannot be read"); }
}

function wordsOfSecret(env) {
  const secret = (env.NEUTRAL_WORDS ?? "").trim();
  if (!secret) return null;
  const bad = new Stop("the secret NEUTRAL_WORDS is not one line of base64 with a list in it");
  if (secret.length % 4 || !/^[A-Za-z0-9+/]+={0,2}$/.test(secret)) throw bad;
  let words;
  try { words = readWords(new TextDecoder("utf-8", { fatal: true }).decode(Buffer.from(secret, "base64"))); } catch { throw bad; }
  if (!words.list.length && !words.short.length) throw bad;
  return words;
}

function payload(env) {
  try { return JSON.parse(readFileSync(env.GITHUB_EVENT_PATH, "utf8")); } catch { throw new Stop("the event of this run cannot be read"); }
}
function fromFork(env) {
  if (env.GITHUB_EVENT_NAME !== "pull_request") return false;
  const pr = payload(env).pull_request;
  return pr?.head?.repo?.full_name !== pr?.base?.repo?.full_name;
}
/** What the event publishes beside the tree. The texts come from the event's file, never from a `run:` line. */
function eventOf(env) {
  const texts = [["the branch name", env.GITHUB_HEAD_REF || env.GITHUB_REF_NAME || ""]];
  if (env.GITHUB_EVENT_NAME === "pull_request") {
    const pr = payload(env).pull_request;
    texts.push(["the title", pr?.title ?? ""], ["the description", pr?.body ?? ""]);
    return { texts };
  }
  if (env.GITHUB_REF === "refs/heads/main") return { texts, treeOnly: true };
  if (env.GITHUB_EVENT_NAME === "push") return { texts, push: true, before: payload(env).before };
  return { texts, push: env.GITHUB_REF === "refs/heads/stage" };
}

if (process.argv[1] && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  try { process.exitCode = main(process.argv.slice(2), process.env); }
  // Only our own words: a system message could carry a path or a value.
  catch (e) { console.error(`neutral: ${e instanceof Stop ? e.message : "stopped by an unexpected error"}`); process.exitCode = 2; }
}
