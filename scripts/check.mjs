/**
 * The checks a change needs: chosen from the diff, run, and remembered for exactly this state of the files.
 *
 *   node scripts/check.mjs plan|run [fast|standard|full|visual] [--base REF] [--again]
 *   node scripts/check.mjs plan MODE --files a,b      what a change of these files would need
 *
 * Exit: 0 PASSED, 1 FAILED, 2 usage, 3 INCOMPLETE (a check could not run here, nothing to check, or the files changed meanwhile).
 * OPEN lists what these checks do not show; it does not change the exit code. Modes and rules: docs/testing.md.
 */
import { execFileSync } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, realpathSync, renameSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { run } from "./check/run.mjs";
import { CRATES, MODES, READERS, select } from "./check/select.mjs";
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
  if (c.id === "bench check") return process.platform === "linux" ? { steps: [cargo(["check", "--manifest-path", "tools/sync-bench/client/Cargo.toml"], 20 * MIN, { compile: true })] } : { skip: "Linux only" };
  if (c.id.startsWith("server ") && !process.env.ZIG && !onPath("zig")) return { absent: "Zig 0.16 is not here: put it on PATH or set ZIG" };
  if (c.id === "server check") return { steps: [cargo(["check", "--locked", "--bin", "deck-server"], 40 * MIN, { cwd: "server", compile: true })] };
  if (c.id === "server test") {
    const test = ["test", "--locked", "-p", "deck-server", "--test", "tasks"], cwd = "server";
    return { steps: [cargo(["build", "--locked", "-p", "deck-agent", "--example", "fake_agent"], 30 * MIN, { cwd, compile: true }), cargo([...test, "--no-run"], 40 * MIN, { cwd, compile: true }), cargo([...test, "--", "--test-threads=1"], 15 * MIN, { cwd, tests: "cargo" })] };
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

/** → { result, detail, compileMs, runMs } */
export async function runCheck({ steps, otherwise }, root) {
  let compileMs = 0, runMs = 0, said = "";
  const go = async (list) => {
    for (const s of list) {
      const json = s.tests === "vitest" ? join(tmpdir(), `deck-check-${randomUUID()}.json`) : null;
      const r = await run(s.cmd, json ? [...s.args, "--reporter=default", "--reporter=json", `--outputFile.json=${json}`] : s.args, { cwd: s.cwd ? join(root, s.cwd) : root, env: s.env, limit: s.limit });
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

const ORDER = ["neutral", "version", "fmt", "typecheck", "ui", "clippy", "test", "check", "visual"];
const rank = (id) => ORDER.findIndex((o) => id.endsWith(o));

async function main(argv) {
  const usage = (why) => { console.error(`${why}\nusage: node scripts/check.mjs plan|run [${MODES.join("|")}] [--base REF] [--again] [--files a,b (plan)]`); return 2; };
  const words = [], opts = {};
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === "--again") opts.again = true;
    else if (argv[i] === "--base" || argv[i] === "--files") { opts[argv[i].slice(2)] = argv[++i]; if (!argv[i]) return usage(`${argv[i - 1]} needs a value`); }
    else words.push(argv[i]);
  }
  const [what, mode = "standard", ...rest] = words;
  if (!["plan", "run"].includes(what) || !MODES.includes(mode) || rest.length || (opts.files && what === "run")) return usage("unknown arguments");

  const from = performance.now();
  const root = fileURLToPath(new URL("..", import.meta.url)), git = gitIn(root);
  const tree = treeOf(root);
  let base;
  try { base = opts.base ? git(["rev-parse", "--verify", `${opts.base}^{commit}`]) : git(["merge-base", "HEAD", "origin/stage"]); } catch { return usage(`no base: ${opts.base ?? "origin/stage"} is unknown (git fetch, or --base REF)`); }
  const changes = opts.files ? opts.files.split(",").map((path) => ({ path, deleted: !existsSync(join(root, path)) })) : changesOf(root, base, tree);
  const tests = git(["ls-tree", "-r", "--name-only", tree, "src", "plugins", "scripts"]).split("\n").filter((f) => /^(src\/.*\.test\.ts|plugins\/.*\.test\.mjs|scripts\/check\.test\.mjs)$/.test(f));
  const plan = select(mode, changes, tests);
  plan.checks.sort((a, b) => rank(a.id) - rank(b.id));

  const kept = store(resolve(root, git(["rev-parse", "--git-common-dir"]), "deck-checks"));
  kept.tidy();
  const lock = (() => { try { return readFileSync(join(root, "node_modules/.package-lock.json"), "utf8"); } catch { return ""; } })();
  const keyOf = (id, how) => createHash("sha256").update(JSON.stringify([tree, id, how, id === "visual" ? base : "", process.platform, process.arch, process.version, lock])).digest("hex").slice(0, 32);
  const short = tree.slice(0, 10), secs = (ms) => `${(ms / 1000).toFixed(1)} s`;

  console.log(`${mode}: ${changes.length} files changed from ${base.slice(0, 10)}, state ${short}`);
  const fault = plan.checks.some((c) => c.id === "visual" || commandOf(c, root).packages) ? packagesFault(root) : null;
  console.log(`prepared in ${secs(performance.now() - from)}`);

  const results = [];
  for (const c of plan.checks) {
    const how = c.id === "visual" ? { steps: [] } : commandOf(c, root);
    const key = keyOf(c.id, c.id === "visual" ? [c.behaviour, String(c.scenarios), c.all, c.why] : how.steps?.map(spell));
    const old = how.fresh || opts.again ? null : kept.get(key);
    console.log(`\n${c.id}`);
    for (const w of c.why.slice(0, 8)) console.log(`  because ${w}`);
    if (c.why.length > 8) console.log(`  and ${c.why.length - 8} more`);
    for (const s of how.steps ?? []) console.log(`  $ ${spell(s)}`);
    if (how.skip) { plan.open.push(`${c.id}: ${how.skip}`); console.log(`  left open: ${how.skip}`); continue; }
    if (what === "plan") { console.log(old ? `  passed ${old.at} for this state` : how.absent ? `  cannot run here: ${how.absent}` : "  to run"); continue; }
    let r;
    if (old) r = { ...old, result: "PASSED", reused: true };
    else if (how.absent) r = { result: "INCOMPLETE", detail: how.absent };
    else if (fault && (how.packages || c.id === "visual")) r = { result: "INCOMPLETE", detail: fault };
    else {
      r = c.id === "visual" ? await visual({ root, base, screens: c, log: (t) => console.log(`  ${t}`) }) : await runCheck(how, root);
      if (r.result === "FAILED") kept.drop(key);
      // What the check itself says it could not see.
      if (how.fresh) r.open = [...(r.said ?? "").matchAll(/^OPEN: (.+)$/gm)].map((m) => `${c.id}: ${m[1]}`);
    }
    plan.open.push(...(r.open ?? []));
    // `fresh`: its result rests on more than the files.
    results.push({ key: how.fresh ? null : key, id: c.id, ...r });
    console.log(`  ${r.reused ? `reused, passed ${old.at}` : r.result}${r.reused ? "" : `  compile ${secs(r.compileMs ?? 0)}, run ${secs(r.runMs ?? 0)}`}${r.detail ? `  ${r.detail.split("\n").join("\n    ")}` : ""}`);
  }

  if (plan.left.length) console.log(`\nLEFT OUT\n${plan.left.map((x) => `  ${x}`).join("\n")}`);
  if (plan.open.length) console.log(`\nOPEN\n${plan.open.map((x) => `  ${x}`).join("\n")}`);
  if (what === "plan") return 0;

  let verdict = results.some((r) => r.result === "FAILED") ? "FAILED" : results.some((r) => r.result !== "PASSED") ? "INCOMPLETE" : "PASSED", why = "";
  if (!results.length) { verdict = "INCOMPLETE"; why = changes.length ? " nothing was run" : " nothing changed"; }
  if (treeOf(root) !== tree) { if (verdict === "PASSED") verdict = "INCOMPLETE"; why = " the files changed during the run"; }
  else for (const r of results) if (r.result === "PASSED" && r.key && !r.reused) kept.put(r.key, { at: new Date().toISOString(), detail: r.detail, open: r.open });
  const names = (x) => results.filter((r) => r.result === x).map((r) => r.id).join(", ");
  if (names("FAILED")) console.log(`\nfailed: ${names("FAILED")}`);
  if (names("INCOMPLETE")) console.log(`\ncould not run: ${names("INCOMPLETE")}`);
  console.log(`\n${mode} ${short} ${verdict}${why}, ${results.filter((r) => r.reused).length} of ${results.length} reused, OPEN ${plan.open.length}, ${secs(performance.now() - from)}${plan.note ? `, ${plan.note}` : ""}`);
  return { PASSED: 0, FAILED: 1, INCOMPLETE: 3 }[verdict];
}

if (process.argv[1] && existsSync(process.argv[1]) && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) process.exitCode = await main(process.argv.slice(2));
