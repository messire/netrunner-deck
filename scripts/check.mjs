/**
 * The checks a change needs: chosen from the diff, run, and remembered for the files each of them rests on.
 *
 *   node scripts/check.mjs start [--base REF]         where the task of this branch begins; asked for once, before the first commit
 *   node scripts/check.mjs plan|run [fast|standard|full|visual] [--base REF] [--again] [--serial]     --serial: one check after the other
 *   node scripts/check.mjs plan MODE --files a,b      what a change of these files would need
 *   node scripts/check.mjs report [--task A,B] [--batch A,B] [--since ISO] [--json]      where the time went
 *   node scripts/check.mjs note start|end work|review|wait [--result WORD]                what no check shows; also `note import FILE`
 *
 * --task, --batch, --role (or DECK_CHECK_TASK, DECK_CHECK_BATCH, DECK_CHECK_ROLE) say for whom; --reason TEXT says why --again.
 *
 * Exit: 0 PASSED, 1 FAILED, 2 usage, 3 INCOMPLETE (a check could not run here, nothing to check, or the files changed meanwhile).
 * OPEN lists what these checks do not show; it does not change the exit code. Modes and rules: docs/testing.md.
 */
import { execFileSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, realpathSync, renameSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { budget, folderOf, folders, needOf } from "./check/budget.mjs";
import { keyOf } from "./check/inputs.mjs";
import { begin, clean, machine, nameOf, note, read as readJournal } from "./check/journal.mjs";
import { report, text as reportText } from "./check/report.mjs";
import { run } from "./check/run.mjs";
import { testModules } from "./check/rust.mjs";
import { CRATES, MODES, READERS, select } from "./check/select.mjs";
import { turn } from "./check/turn.mjs";
import { visual } from "./check/visual.mjs";

const MIN = 60_000, DAY = 24 * 60 * MIN;
const gitIn = (root) => (args, env = {}) => execFileSync("git", args, { cwd: root, encoding: "utf8", env: { ...process.env, ...env }, maxBuffer: 1e9, stdio: ["ignore", "pipe", "pipe"], windowsHide: true }).trim();

/** The id of the files as they are: staged, unstaged and new ones. Committing them does not change it. */
export function treeOf(root) {
  const git = gitIn(root), index = join(tmpdir(), `deck-check-${randomUUID()}`);
  try {
    const own = resolve(root, git(["rev-parse", "--git-path", "index"]));
    if (existsSync(own)) {
      copyFileSync(own, index);
      // Git looks into a file as new as its index even when size and time are the same; the copy must not look younger.
      const at = Math.floor(statSync(own).mtimeMs) / 1000;
      utimesSync(index, at, at);
    }
    git(["add", "-A"], { GIT_INDEX_FILE: index });
    return git(["write-tree"], { GIT_INDEX_FILE: index });
  } finally { rmSync(index, { force: true }); }
}

/** What changed from the base to the tree; a renamed file is a deletion and a new file. */
export const changesOf = (root, base, tree) => gitIn(root)(["diff", "--name-status", "--no-renames", "-z", base, tree]).split("\0").reduce((all, x, i, list) => (i % 2 || !x ? all : [...all, { path: list[i + 1], deleted: x === "D" }]), []);

/** The tree with nothing in it: seen from there every file is new. Git knows it without having it. */
const NOTHING = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/** What a branch remembers in the git settings, which forget it with the branch: `deck-base`, where its task began, `deck-checked`, what passed last. */
export function memory(root) {
  const git = gitIn(root), ask = (...a) => { try { return git(a) || null; } catch { return null; } };
  const branch = ask("symbolic-ref", "--short", "-q", "HEAD");
  return {
    branch,
    commit: (ref) => ask("rev-parse", "--verify", "-q", `${ref}^{commit}`),
    fork: () => ask("merge-base", "HEAD", "origin/stage"),
    has: (id) => ask("cat-file", "-t", id) !== null,
    get: (name) => branch && ask("config", "--get", `branch.${branch}.${name}`),
    put: (name, value) => branch && ask("config", `branch.${branch}.${name}`, value),
  };
}

/** Null when the installed packages are the locked ones. */
export function packagesFault(root) {
  const read = (f) => JSON.parse(readFileSync(join(root, f), "utf8")).packages;
  let here;
  try { here = read("node_modules/.package-lock.json"); } catch { return "node_modules is missing: run npm ci"; }
  const other = Object.entries(read("package-lock.json")).filter(([name, p]) => name && (here[name] ? here[name].version !== p.version : !p.optional));
  return other.length ? `node_modules is not as locked (${other.length} packages, ${other[0][0]}): run npm ci` : null;
}

/** Results of this repository's worktrees, one file each. Only a pass is kept; a failure takes it away. */
export function store(dir) {
  const at = (key) => join(dir, `${key}.json`);
  return {
    get(key) { try { return JSON.parse(readFileSync(at(key), "utf8")); } catch { return null; } },
    put(key, value) { mkdirSync(dir, { recursive: true }); const tmp = join(dir, `${randomUUID()}.tmp`); writeFileSync(tmp, JSON.stringify(value)); renameSync(tmp, at(key)); },
    drop(key) { rmSync(at(key), { force: true }); },
    tidy(now = Date.now()) { if (existsSync(dir)) for (const f of readdirSync(dir)) try { if (now - statSync(join(dir, f)).mtimeMs > 14 * DAY) rmSync(join(dir, f)); } catch { /* another run took it */ } },
  };
}

export const testsRun = (out) => [...out.matchAll(/^running (\d+) tests?$/gm)].reduce((n, m) => n + Number(m[1]), 0);

const onPath = (name) => (process.env.PATH ?? "").split(delimiter).some((d) => ["", ".exe"].some((e) => existsSync(join(d, name + e))));
const cargo = (args, limit, more = {}) => ({ cmd: "cargo", args, limit, ...more });
const node = (args, limit, more = {}) => ({ cmd: process.execPath, args, limit, ...more });

/** The commands of a check: `steps` in order; `compile` marks what only builds. `absent`: why it cannot run here; `skip`: not for this system. */
export function commandOf(c, root) {
  const vitest = (args) => node(["node_modules/vitest/vitest.mjs", ...args], 10 * MIN, { tests: "vitest" });
  if (c.id === "version") return { steps: [node(["scripts/sync-version.mjs", "--check"], MIN)] };
  if (c.id === "neutral") {
    if (!existsSync(join(root, "scripts/neutral.mjs"))) return { skip: "scripts/neutral.mjs is not in this tree" };
    return { fresh: true, steps: [node(["scripts/neutral.mjs"], 5 * MIN, { env: process.env.DECK_NEUTRAL_WORDS ? { DECK_NEUTRAL_WORDS: process.env.DECK_NEUTRAL_WORDS } : {} })] };
  }
  if (c.id === "neutral test") return existsSync(join(root, "scripts/neutral.test.mjs")) ? { steps: [node(["--test", "scripts/neutral.test.mjs"], 5 * MIN)] } : { skip: "scripts/neutral.test.mjs is not in this tree" };
  if (c.id === "typecheck") return { packages: true, steps: [node(["node_modules/typescript/bin/tsc", "--noEmit"], 5 * MIN)] };
  if (c.id === "ui") {
    const tests = [...(c.tests ?? [])].sort(), related = [...(c.related ?? [])].sort();
    const args = c.all ? ["run"] : related.length ? ["related", ...related, ...tests, "--run"] : ["run", ...tests];
    return { packages: true, steps: [vitest(args)], otherwise: c.all || !related.length ? undefined : [vitest(["run", ...READERS[0].tests])] };
  }
  if (c.id === "bench check") return process.platform === "linux" ? { steps: [cargo(["check", "--locked", "--manifest-path", "tools/sync-bench/client/Cargo.toml"], 20 * MIN, { compile: true })] } : { skip: "Linux only" };
  if (c.id.startsWith("server ") && !process.env.ZIG && !onPath("zig")) return { absent: "Zig 0.16 is not here: put it on PATH or set ZIG" };
  if (c.id === "server check") return { steps: [cargo(["check", "--locked", "--bin", "deck-server"], 40 * MIN, { cwd: "server", compile: true })] };
  if (c.id === "server test") {
    const test = ["test", "--locked", "-p", "deck-server", "--test", "tasks"], cwd = "server";
    return { steps: [cargo(["build", "--locked", "-p", "deck-agent", "--example", "fake_agent"], 30 * MIN, { cwd, compile: true }), cargo([...test, "--no-run"], 40 * MIN, { cwd, compile: true }), cargo([...test, "--", "--test-threads=1"], 15 * MIN, { cwd, tests: "cargo" })] };
  }
  if (c.id === "server unit") {
    // One thread: they share one process, and many set its environment.
    const test = ["test", "--locked", "-p", "deck-server", "--bin", "deck-server"], cwd = "server";
    return { steps: [cargo([...test, "--no-run"], 40 * MIN, { cwd, compile: true }), cargo([...test, "--", "--test-threads=1"], 15 * MIN, { cwd, tests: "cargo" })] };
  }
  const [name, step] = c.id.split(" ");
  const own = CRATES.includes(name);
  const where = own ? ["-p", name] : ["--manifest-path", "src-tauri/Cargo.toml"], cwd = own ? "server" : undefined;
  if (step === "fmt") return { steps: [cargo(["fmt", ...where, ...(own ? [] : ["--all"]), "--", "--check"], 2 * MIN, { cwd })] };
  if (step === "clippy") return { steps: [cargo(["clippy", ...where, "--all-targets", "--", "-D", "warnings"], 30 * MIN, { cwd, compile: true })] };
  const test = ["test", ...(own ? ["--locked"] : []), ...where], env = name === "deck-constructs" ? { DECK_NEEDS_WALLS: "1" } : {};
  const filter = c.all ? [] : ["--", ...[...(c.filter ?? [])].sort()];
  const go = (f) => cargo([...test, ...f], 15 * MIN, { cwd, env, tests: "cargo", filters: f.slice(1) });
  return { steps: [cargo([...test, "--no-run"], 30 * MIN, { cwd, env, compile: true }), go(filter)], otherwise: filter.length ? [go([])] : undefined };
}
const spell = (s) => `${s.cwd ? `(${s.cwd}) ` : ""}${Object.entries(s.env ?? {}).filter(([k]) => k === "DECK_NEEDS_WALLS").map(([k, v]) => `${k}=${v} `).join("")}${s.cmd === process.execPath ? "node" : s.cmd} ${s.args.join(" ")}`;

/** → { result, detail, compileMs, runMs }; `stage`: its place in the journal. built: called when only the tests are left; started: when cargo has let go of the build folder. */
export async function runCheck({ steps, otherwise }, root, stage, { built, started } = {}) {
  let compileMs = 0, runMs = 0, said = "";
  const go = async (list) => {
    for (const s of list) {
      const json = s.tests === "vitest" ? join(tmpdir(), `deck-check-${randomUUID()}.json`) : null;
      if (!s.compile) await built?.();
      const step = stage?.begin(s.compile ? "compile" : "execute");
      const r = await run(s.cmd, json ? [...s.args, "--reporter=default", "--reporter=json", `--outputFile.json=${json}`] : s.args, { cwd: s.cwd ? join(root, s.cwd) : root, env: s.env, limit: s.limit, said: s.tests === "cargo" ? (out) => { if (/^ +Running /m.test(out)) void started?.(); } : undefined });
      step?.end({ state: r.state, code: r.code });
      said = r.out;
      if (s.compile) compileMs += r.ms; else runMs += r.ms;
      let ran = s.tests === "cargo" ? testsRun(r.out) : null;
      if (json) { try { ran = JSON.parse(readFileSync(json, "utf8")).numTotalTests; } catch { ran = 0; } rmSync(json, { force: true }); }
      const tail = `${spell(s)}\n${r.out.trim().split("\n").slice(-40).join("\n")}`;
      if (r.state === "missing") return { result: "INCOMPLETE", detail: `${s.cmd} is not here` };
      if (r.state === "timeout") return { result: "FAILED", detail: `not done after ${s.limit / 1000} s, ended\n${tail}` };
      if (r.code !== 0) return { result: "FAILED", detail: tail };
      if (s.filters?.some((f) => !new RegExp(`^test (.*::)?${f}`, "m").test(r.out))) ran = 0;
      if (ran === 0) return { result: "NONE", detail: `0 tests ran\n${tail}` };
      if (ran) return { result: "PASSED", detail: `${ran} tests` };
    }
    return { result: "PASSED", detail: "" };
  };
  let r = await go(steps);
  // Too narrow a choice is widened, never taken for a pass.
  if (r.result === "NONE" && otherwise) r = await go(otherwise);
  if (r.result === "NONE") r.result = "FAILED";
  return { ...r, compileMs, runMs, said };
}

const ORDER = ["neutral", "version", "fmt", "typecheck", "ui", "clippy", "test", "check", "unit", "visual"];
/** Beside each other: first what is over in a moment, then what takes longest, so that nothing long is left for the end. */
const BESIDE = ["neutral", "version", "fmt", "server unit", "server test", "ui", "test", "check", "clippy", "typecheck", "visual"];
const rank = (id, order = ORDER) => order.findIndex((o) => id.endsWith(o));

const VALUES = ["base", "files", "task", "batch", "role", "reason", "result", "since"];

async function main(argv) {
  const usage = (why) => { console.error(`${why}\nusage: node scripts/check.mjs start [--base REF]\n       node scripts/check.mjs plan|run [${MODES.join("|")}] [--base REF] [--again [--reason TEXT]] [--files a,b (plan)] [--serial (run)]\n       node scripts/check.mjs note start|end work|review|wait [--result WORD] | note import FILE\n       node scripts/check.mjs report [--since ISO] [--json]\n       all: [--task T] [--batch B] [--role R]`); return 2; };
  const words = [], opts = {};
  for (let i = 0; i < argv.length; i++) {
    const name = argv[i].slice(2);
    if (["--again", "--serial", "--json"].includes(argv[i])) opts[name] = true;
    else if (argv[i].startsWith("--") && VALUES.includes(name)) { opts[name] = argv[++i]; if (!argv[i]) return usage(`--${name} needs a value`); }
    else words.push(argv[i]);
  }
  const [what, mode = "standard", ...rest] = words;
  // For whom: a wrong name on the command line is refused; one from the environment stops no check.
  const who = {};
  for (const k of ["task", "batch", "role"]) {
    const given = opts[k]?.split(what === "report" ? "," : undefined).map(nameOf);
    if (given?.includes(null)) return usage(`--${k}: a short name without spaces`);
    who[k] = given?.[0] ?? (what === "report" ? undefined : nameOf(process.env[`DECK_CHECK_${k.toUpperCase()}`]) ?? undefined);
    if (["task", "batch"].includes(k) && what === "report" && given) who[k] = given;
  }
  const only = (...names) => Object.keys(opts).find((k) => !["task", "batch", "role", ...names].includes(k));
  if (what === "note" || what === "report") {
    const stray = what === "note" ? only("result") : only("since", "json") ?? (opts.role && "role") ?? words[1];
    if (stray) return usage(`${what} does not take ${stray}`);
    const at = fileURLToPath(new URL("..", import.meta.url)), dir = resolve(at, gitIn(at)(["rev-parse", "--git-common-dir"]), "deck-journal");
    if (what === "note") {
      if (opts.result && !nameOf(opts.result)) return usage("--result: one word");
      try { console.log(note(dir, words.slice(1), { ...who, result: opts.result })); return 0; } catch (e) { return usage(e.message); }
    }
    const since = opts.since && Date.parse(opts.since);
    if (Number.isNaN(since)) return usage("--since: a time such as 2026-01-31T09:00Z");
    const r = report(readJournal(dir), { task: who.task, batch: who.batch, since });
    console.log(opts.json ? JSON.stringify(r, null, 2) : reportText(r));
    return r.from === null ? 3 : 0;
  }
  const from = performance.now();
  const root = fileURLToPath(new URL("..", import.meta.url)), git = gitIn(root), own = memory(root);
  if (what === "start") {
    if (words.length > 1 || only("base")) return usage("unknown arguments");
    if (!own.branch) return usage("no branch here to remember it for: give each run its --base");
    const had = own.get("deck-base"), base = opts.base ? own.commit(opts.base) : had ? own.commit(had) : own.fork();
    if (!base) return usage(`no base: ${opts.base ?? had ?? "origin/stage"} is unknown (git fetch, or --base REF)`);
    if (base !== had) own.put("deck-base", base);
    if (own.get("deck-base") !== base) return usage("git did not take it: try again");
    console.log(`the task of ${own.branch} began at ${base.slice(0, 10)}${base === had ? ", as recorded before" : ""}`);
    return 0;
  }
  if (!["plan", "run"].includes(what) || !MODES.includes(mode) || rest.length || only("base", "again", "reason", ...(what === "plan" ? ["files"] : ["serial"])) || (opts.reason && !opts.again)) return usage("unknown arguments");

  // One spelling for all worktrees: on Windows git says a long name where the folder was opened under its short one.
  const common = realpathSync.native(resolve(root, git(["rev-parse", "--git-common-dir"])));
  // Written before the work: a run that is killed or hangs is in the journal too. A plan is no work.
  const journal = what === "run" ? begin(join(common, "deck-journal"), { mode, ...who, reason: opts.reason && clean(opts.reason), machine: machine() }) : null;
  const preparing = journal?.begin("prepare");
  const tree = treeOf(root);
  // The base: as told, as recorded when the task began, or where the branch left origin/stage. None of them there: everything counts as changed.
  const told = opts.base && own.commit(opts.base), recorded = own.get("deck-base");
  if (opts.base && !told) { journal?.end({ result: "INCOMPLETE" }); return usage(`no base: ${opts.base} is unknown (git fetch, or another --base)`); }
  const mine = recorded ? own.commit(recorded) : own.fork(), base = told || mine, baseless = base ? null : `the base is unknown (${recorded ? `${recorded.slice(0, 10)}, recorded by start, is gone` : "no origin/stage"})`;
  const changes = opts.files ? opts.files.split(",").map((path) => ({ path, deleted: !existsSync(join(root, path)) })) : changesOf(root, base ?? NOTHING, tree);
  const files = git(["ls-tree", "-r", "-z", "--name-only", tree]).split("\0").filter(Boolean), tests = files.filter((f) => /^(src\/.*\.test\.ts|plugins\/.*\.test\.mjs|scripts\/check(\.runs)?\.test\.mjs)$/.test(f));
  const alone = changes.some((c) => c.path.endsWith(".rs")) ? testModules(files, (f) => { try { return readFileSync(join(root, f), "utf8"); } catch { return ""; } }) : undefined;
  const plan = select(baseless && mode !== "visual" ? "full" : mode, changes, tests, alone);
  const beside = what === "run" && !opts.serial, order = beside ? BESIDE : ORDER;
  plan.checks.sort((a, b) => rank(a.id, order) - rank(b.id, order));

  const kept = store(join(common, "deck-checks"));
  kept.tidy();
  const lock = (() => { try { return readFileSync(join(root, "node_modules/.package-lock.json"), "utf8"); } catch { return ""; } })();
  const idsOf = (t) => git(["ls-tree", "-r", "-z", t]).split("\0").filter(Boolean).map((l) => { const at = l.indexOf("\t"); return [l.slice(at + 1), l.slice(0, at)]; }), ids = idsOf(tree);
  const short = tree.slice(0, 10), secs = (ms) => `${(ms / 1000).toFixed(1)} s`;

  console.log(`${mode}: ${changes.length} files changed from ${base ? `${base.slice(0, 10)} (${told ? "--base" : recorded ? "where the task began" : "where the branch left origin/stage; `start` records it"})` : "nothing"}, state ${short}`);
  if (baseless) console.log(`${baseless}, so everything is checked: git fetch, or start --base REF`);
  // For whoever looks again: only this is new. What is checked is still the whole task.
  const [checked, when] = own.get("deck-checked")?.split(" ") ?? [];
  if (checked && !opts.files && own.has(checked)) {
    const since = changesOf(root, checked, tree);
    console.log(`since ${checked.slice(0, 10)}, which passed ${when}: ${since.length ? `${since.length} files changed` : "nothing changed"}${since.slice(0, 20).map((c) => `\n  ${c.path}${c.deleted ? " (gone)" : ""}`).join("")}${since.length > 20 ? `\n  and ${since.length - 20} more` : ""}`);
  }
  const fault = plan.checks.some((c) => c.id === "visual" || commandOf(c, root).packages) ? packagesFault(root) : null;
  console.log(`prepared in ${secs(performance.now() - from)}`);
  // `cold`: build folders that are not there yet, so the dependencies are compiled too.
  preparing?.end({ tree: short, rev: git(["rev-parse", "--short=10", "HEAD"]), base: base?.slice(0, 10), files: changes.length, cold: process.env.CARGO_TARGET_DIR ? undefined : ["server", "src-tauri", "tools/sync-bench/client"].filter((d) => !existsSync(join(root, d, "target/debug"))) });

  const results = [], lanes = folders();
  const room = budget(process.env.DECK_CHECK_ROOM === "none" ? null : process.env.DECK_CHECK_ROOM || "machine");
  const one = async (c, i) => {
    // Beside each other each check says all it has to say at its end; only that it waits is said at once.
    const lines = [], say = beside ? (t) => lines.push(t) : console.log, now = (t) => console.log(beside ? `${c.id}: ${t}` : `  ${t}`);
    const how = c.id === "visual" ? { steps: [], absent: baseless } : commandOf(c, root);
    const rest = c.id === "visual" ? [c.behaviour, String(c.scenarios), c.all, c.why, base] : how.steps?.map(spell);
    const keyIn = (list) => keyOf(c.id, [rest, how.packages || c.id === "visual" ? lock : ""], list, root), key = keyIn(ids);
    const look = () => (how.fresh || opts.again ? null : kept.get(key));
    let old = look(), stage;
    say(`\n${c.id}`);
    for (const w of c.why.slice(0, 8)) say(`  because ${w}`);
    if (c.why.length > 8) say(`  and ${c.why.length - 8} more`);
    for (const s of how.steps ?? []) say(`  $ ${spell(s)}`);
    if (how.skip) { plan.open.push(`${c.id}: ${how.skip}`); say(`  left open: ${how.skip}`); if (beside) console.log(lines.join("\n")); return; }
    if (what === "plan") { say(old ? `  passed ${old.at} for the files it rests on` : how.absent ? `  cannot run here: ${how.absent}` : "  to run"); return; }
    const folder = folderOf(c, how) && resolve(root, folderOf(c, how)), cannot = how.absent ?? (fault && (how.packages || c.id === "visual") ? fault : null);
    // In the journal it begins when something happens for it: standing behind this run's own checks is neither work nor waiting.
    const begun = () => (stage ??= journal.begin("check", { id: c.id, key: key.slice(0, 16), why: clean(c.why[0] ?? ""), reasons: c.why.length, cache: how.fresh ? "off" : opts.again ? "again" : old ? "hit" : "miss" }));
    const waiting = (why, text) => { now(text); return begun().begin("wait", { why }); };
    // One order for all that is waited for, so that no two can wait for each other: the folder, the same check elsewhere, room on the machine.
    let lane, place, mine, r, waited;
    try {
      if (!old && !cannot && folder) {
        let w;
        lane = await lanes(folder, () => { w = waiting("another run builds in this folder", "another run builds in the same folder: waiting for it"); });
        w?.end();
        old = look();
      }
      if (old) r = { ...old, result: "PASSED", reused: true };
      else if (cannot) r = { result: "INCOMPLETE", detail: cannot };
      // The same, running for somebody else: its outcome is ours too. Only the store says PASSED; with --again its end is awaited, then it is done anew.
      else while (!r && !place && !how.fresh) {
        const t = await turn(`${common} ${key}`, () => { waited ??= waiting("the same check is running", "the same is running already: waiting for its end"); });
        place = t.end;
        if (opts.again) continue;
        old = look();
        if (old) r = { ...old, result: "PASSED", reused: true };
        else if (["FAILED", "INCOMPLETE"].includes(t.said?.result)) r = { ...t.said, shared: true };
      }
      waited?.end({ state: r ? "joined" : "own turn" });
      let outcome;
      if (!r) try {
        let w;
        mine = await room(needOf(c, how, folder && !existsSync(join(folder, "debug"))), () => { w = waiting("other runs have the room", "other runs have the room on this machine: waiting for it"); });
        w?.end();
        begun();
        if (c.id === "visual") { const step = stage.begin("execute"); r = await visual({ root, base, screens: c, log: (t) => now(t) }); step.end(); }
        else r = await runCheck(how, root, stage, { built: () => mine.shrink(needOf(c)), started: lane });
        // What the check itself says it could not see.
        if (how.fresh) r.open = [...(r.said ?? "").matchAll(/^OPEN: (.+)$/gm)].map((m) => `${c.id}: ${m[1]}`);
        // `fresh`: its result rests on more than the files. Else it counts for this key only if nothing it rests on changed meanwhile.
        else if (keyIn(idsOf(treeOf(root))) !== key) r.changed = true;
        else {
          outcome = { result: r.result, detail: r.detail, open: r.open };
          if (r.result === "PASSED") kept.put(key, { at: new Date().toISOString(), detail: r.detail, open: r.open });
          else if (r.result === "FAILED") kept.drop(key);
        }
      } finally { await place?.(outcome); place = null; }
    } finally { await place?.(); await mine?.leave(); await lane?.(); }
    begun().end({ result: r.result, cache: waited && (r.reused || r.shared) ? "shared" : undefined });
    plan.open.push(...(r.open ?? []));
    results[i] = { id: c.id, ...r };
    say(`  ${r.reused ? `reused, passed ${old.at}` : r.result}${r.shared ? ", as the other run found" : r.reused ? "" : `  compile ${secs(r.compileMs ?? 0)}, run ${secs(r.runMs ?? 0)}`}${r.changed ? ", not kept: what it rests on changed meanwhile" : ""}${r.detail ? `  ${r.detail.split("\n").join("\n    ")}` : ""}`);
    if (beside) console.log(lines.join("\n"));
  };
  if (beside) {
    const broke = (await Promise.allSettled(plan.checks.map(one))).find((x) => x.status === "rejected");
    if (broke) throw broke.reason;
  } else for (const [i, c] of plan.checks.entries()) await one(c, i);
  // A check left open has no result.
  results.splice(0, results.length, ...results.filter(Boolean));

  if (plan.left.length) console.log(`\nLEFT OUT\n${plan.left.map((x) => `  ${x}`).join("\n")}`);
  if (plan.open.length) console.log(`\nOPEN\n${plan.open.map((x) => `  ${x}`).join("\n")}`);
  if (what === "plan") return 0;

  let verdict = results.some((r) => r.result === "FAILED") ? "FAILED" : results.some((r) => r.result !== "PASSED") ? "INCOMPLETE" : "PASSED", why = "";
  if (!results.length) { verdict = "INCOMPLETE"; why = changes.length ? " nothing was run" : " nothing changed"; }
  // Then the state in the last line is not what lies there. Passes whose own files stayed are kept all the same.
  const changed = treeOf(root) !== tree || results.some((r) => r.changed);
  if (changed) { if (verdict === "PASSED") verdict = "INCOMPLETE"; why = " the files changed during the run"; }
  journal.end({ result: verdict, changed: changed || undefined });
  // A run against another base may have covered less than the task.
  if (verdict === "PASSED" && base === mine && ["standard", "full"].includes(mode)) own.put("deck-checked", `${tree} ${new Date().toISOString()}`);
  const names = (x) => results.filter((r) => r.result === x).map((r) => r.id).join(", ");
  if (names("FAILED")) console.log(`\nfailed: ${names("FAILED")}`);
  if (names("INCOMPLETE")) console.log(`\ncould not run: ${names("INCOMPLETE")}`);
  console.log(`\n${mode} ${short} ${verdict}${why}, ${results.filter((r) => r.reused).length} of ${results.length} reused, OPEN ${plan.open.length}, ${secs(performance.now() - from)}${plan.note ? `, ${plan.note}` : ""}${base === mine ? "" : `, seen from ${base.slice(0, 10)} only`}`);
  return { PASSED: 0, FAILED: 1, INCOMPLETE: 3 }[verdict];
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) process.exitCode = await main(process.argv.slice(2));
