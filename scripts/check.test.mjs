import { execFileSync, spawn, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, renameSync, rmSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, posix } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it } from "vitest";
import { changesOf, commandOf, packagesFault, runCheck, testsRun, treeOf } from "./check.mjs";
import { begin, clean, nameOf, note, parseNotes, read as readJournal, tidy } from "./check/journal.mjs";
import { report, text as reportText } from "./check/report.mjs";
import { testModules } from "./check/rust.mjs";
import { run } from "./check/run.mjs";
import { CRATES, LOOK_SAMPLE, OWN_FILES_ONLY, READERS, moduleOf, packagesOf, screensOf, select } from "./check/select.mjs";
import { broken, judge, linesOf } from "./check/visual.mjs";
import { scenarios } from "./visual/scenarios.mjs";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
// A checkout may have CRLF.
const read = (f) => readFileSync(join(ROOT, f), "utf8").replace(/\r\n/g, "\n");
const files = execFileSync("git", ["ls-files", "--cached", "--others", "--exclude-standard"], { cwd: ROOT, encoding: "utf8", maxBuffer: 1e8 }).trim().split("\n").filter((f) => existsSync(join(ROOT, f)));
const tests = files.filter((f) => /^(src\/.*\.test\.ts|plugins\/.*\.test\.mjs|scripts\/check\.test\.mjs)$/.test(f));
const alone = testModules(files, read);
const plan = (mode, ...paths) => {
  const p = select(mode, paths.map((x) => (typeof x === "string" ? { path: x } : x)), tests, alone);
  return { ...p, ids: p.checks.map((c) => c.id).filter((id) => id !== "neutral"), ui: p.checks.find((c) => c.id === "ui") };
};

describe("which checks a change needs", () => {
  it("fast: a local edit runs its own tests and nothing heavy", () => {
    const reply = plan("fast", "src/reports.ts", "src/transcript.ts", "src/dialogue.ts");
    expect(reply.ids).toEqual(["ui"]);
    expect(reply.ui.tests).toEqual(["src/reports.test.ts", "src/transcript.test.ts", "src/dialogue.test.ts"]);
    const slack = plan("fast", "plugins/slack-tasks/tasks.mjs");
    expect(slack.ids).toEqual(["ui"]);
    expect(slack.ui.tests).toEqual(["plugins/slack-tasks/tasks.test.mjs"]);
    expect(slack.left.join()).toContain("bridge.test.mjs");
    expect(plan("fast", "src/constructs.ts").ui.tests).not.toContain("plugins/slack-tasks/bridge.test.mjs");
    expect(plan("fast", "src/theme/themes/zen/index.ts").ui.tests.every((t) => t.startsWith("src/theme/"))).toBe(true);
    expect(plan("fast", "server/crates/deck-agent/src/pages.rs").checks).toEqual([{ id: "deck-agent test", why: ["server/crates/deck-agent/src/pages.rs"], filter: ["pages::"] }]);
  });
  it("standard: a shared file brings all that is built with it", () => {
    expect(plan("standard", "src/components/ChatView.tsx").ids.sort()).toEqual(["typecheck", "ui"]);
    expect(plan("standard", "src/api.ts").ui.related).toEqual(["src/api.ts"]);
    expect(plan("standard", "plugins/slack-common/slack.mjs").ui.tests).toEqual(["plugins/slack-tasks/bridge.test.mjs"]);
    expect(plan("standard", "server/crates/deck-accounts/src/pack.rs").ids).toEqual(expect.arrayContaining(["deck-accounts test", "tauri test", "tauri clippy", "server check", "bench check"]));
  });
  it("the node protocol is checked on both sides, and the bench is named, never run", () => {
    for (const f of ["server/crates/deck-agent/fixtures/node-sync.json", "server/crates/deck-agent/src/pages.rs", "src-tauri/src/node/fold.rs", "src-tauri/src/lanes.rs", "server/src/deck_server/flow.rs", "server/src/api/transcript.rs"]) {
      const p = plan("standard", f);
      expect(p.ids, f).toEqual(expect.arrayContaining(["deck-agent test", "tauri test", "server check", "bench check", "ui"]));
      expect(p.ui.tests, f).toEqual(expect.arrayContaining(["src/node.test.ts", "src/pages.test.ts"]));
      expect(p.open.join(), f).toContain("sync-bench");
      expect(plan("fast", f).open.join(), f).toContain("sync-bench");
    }
    expect(plan("standard", "src/node.ts").open.join()).not.toContain("sync-bench");
  });
  it("the end tests of tasks run for what they go through", () => {
    for (const f of ["server/tests/tasks.rs", "server/src/deck_server/agent_host.rs", "server/src/api/agent/runs.rs", "server/crates/deck-work/src/desk.rs", "server/crates/deck-agent/examples/fake_agent.rs"]) {
      expect(plan("standard", f).ids, f).toContain("server test");
      expect(plan("fast", f).ids, f).not.toContain("server test");
    }
    expect(plan("standard", "server/src/config.rs").ids).not.toContain("server test");
  });
  it("a mixed change is the sum of its parts, each check once", () => {
    const p = plan("standard", "src/reports.ts", "src/api.ts", "server/crates/deck-constructs/src/queue.rs");
    expect(new Set(p.ids).size).toBe(p.ids.length);
    expect(p.ids).toEqual(expect.arrayContaining(["ui", "typecheck", "deck-constructs test", "server check"]));
    expect(p.ui.related).toEqual(["src/reports.ts", "src/api.ts"]);
  });
  it("a proven test module brings its own package and its readers, everything shared or built brings all", () => {
    const own = ["deck-constructs clippy", "deck-constructs fmt", "deck-constructs test", "ui"], file = "server/crates/deck-constructs/src/queue_tests.rs";
    const p = plan("standard", file);
    expect(p.ids.sort()).toEqual(own);
    expect(p.checks.find((c) => c.id === "deck-constructs clippy").why).toEqual([`${file}: a test module of this package`]);
    expect(p.left.join()).toContain("deck-accounts, deck-work, tauri, server, bench: ");
    const wide = [...own, "tauri test", "deck-work clippy", "server check", "bench check"];
    // Beside other code; gone, so that nothing declares it; a fixture of several packages; the code itself.
    expect(plan("standard", file, "server/crates/deck-constructs/src/queue.rs").ids).toEqual(expect.arrayContaining(wide));
    expect(plan("standard", { path: file, deleted: true }).ids).toEqual(expect.arrayContaining(wide));
    expect(plan("standard", file, "docs/plugins.md").ids.sort()).toEqual(own);
    expect(plan("standard", "server/fixtures/orch/deck.harness.get.json").ids).toEqual(expect.arrayContaining(["deck-work test", "deck-accounts test", "deck-agent test", "deck-constructs test", "server check"]));
    expect(plan("standard", "server/crates/deck-agent/src/node/tests.rs")).toMatchObject({ ids: expect.not.arrayContaining(["tauri test", "server test"]), open: [] });
    expect(plan("standard", "server/crates/deck-constructs/build.rs").ids).toEqual(plan("full", "README.md").ids);
  });
  it("what is gone, and an unknown path, take more", () => {
    for (const mode of ["fast", "standard"]) expect(plan(mode, { path: "src/kept.ts", deleted: true }).ui.all).toBe(true);
    expect(plan("fast", { path: "server/crates/deck-agent/src/loops.rs", deleted: true }).checks[0]).toMatchObject({ id: "deck-agent test", all: true });
    expect(plan("standard", "src/data/new.bin").ui.all).toBe(true);
    const p = plan("standard", "somewhere/else.txt");
    expect(p.ids).toEqual(plan("full", "README.md").ids);
    expect(p.ui.why.join()).toContain("unknown path");
    expect(plan("standard", "package-lock.json").ids).toEqual(p.ids);
  });
  it("documentation alone runs no tests and says so; a read document does", () => {
    expect(plan("standard", "docs/plugins.md")).toMatchObject({ ids: [], note: "documentation only, no tests" });
    expect(plan("fast", "docs/plugins.md").checks.map((c) => c.id)).toEqual(["neutral"]);
    expect(plan("standard", "docs/constructs.md").ids).toEqual(expect.arrayContaining(["ui", "deck-constructs test"]));
  });
  it("full does not look at the change", () => {
    expect(plan("full", "README.md").ids).toEqual(plan("full", "src/api.ts", "server/src/main.rs").ids);
    expect(plan("full", "server/src/main.rs").open.join()).toContain("run by nobody");
    for (const mode of ["fast", "standard", "full"]) expect(plan(mode, "server/crates/ghostty-vt/src/lib.rs").open.join()).toContain("ghostty-vt are run by nobody");
  });
  it("visual: the screens of a component, everything for a shared part, nothing without interface", () => {
    expect(screensOf(["src/reports.ts", "server/src/main.rs"])).toBe(null);
    const chat = screensOf(["src/components/ChatView.tsx"]);
    expect(chat.all).toBe(false);
    expect(scenarios.filter((s) => chat.scenarios(s.name)).every((s) => s.name.startsWith("deck-chat-"))).toBe(true);
    for (const f of ["src/styles.css", "src/theme/css.ts", "src/ui/Button.tsx", "src/components/NewThing.tsx"]) expect(screensOf(["src/components/ChatView.tsx", f]).all, f).toBe(true);
    // The tables name what exists.
    const behaviour = read("scripts/visual/behaviour.mjs");
    for (const f of files.filter((x) => x.startsWith("src/components/"))) {
      const s = screensOf([f]);
      for (const n of s.behaviour ?? []) expect(behaviour, `${f}: ${n}`).toMatch(new RegExp(`^await run(Real)?\\("${n}"`, "m"));
      if (s.scenarios) expect(scenarios.some((x) => s.scenarios(x.name)), f).toBe(true);
    }
    for (const n of LOOK_SAMPLE) expect(scenarios.some((s) => s.name === n), n).toBe(true);
  });
});

describe("a test module of Rust is proven, not guessed", () => {
  const proven = (tree) => [...testModules(Object.keys(tree), (f) => tree[f])].sort();
  const base = { "a/Cargo.toml": "", "a/src/lib.rs": "mod q;\n", "a/src/q.rs": '#[cfg(test)]\n#[path = "q_tests.rs"]\nmod tests;\n', "a/src/q_tests.rs": "mod deep;\n", "a/src/q_tests/deep.rs": "", "b/Cargo.toml": "", "b/src/lib.rs": "" };
  it("declared under cfg(test), itself or above it", () => {
    expect(proven(base)).toEqual(["a/src/q_tests.rs", "a/src/q_tests/deep.rs"]);
    expect(proven({ ...base, "a/src/q.rs": "#[cfg(all(test, unix))]\nmod t;\n", "a/src/q/t.rs": "" })).toEqual(["a/src/q/t.rs"]);
  });
  it("any other way to it takes the proof away", () => {
    const without = (more) => expect(proven({ ...base, ...more }), JSON.stringify(more)).toEqual([]);
    without({ "a/src/q.rs": '#[path = "q_tests.rs"]\nmod tests;\n' });
    without({ "a/src/q.rs": '#[cfg(any(test, feature = "x"))]\n#[path = "q_tests.rs"]\nmod tests;\n' });
    without({ "a/src/q.rs": '#[cfg(not(test))]\n#[path = "q_tests.rs"]\nmod tests;\n' });
    without({ "a/src/lib.rs": 'mod q;\n#[path = "q_tests.rs"]\nmod again;\n' });
    without({ "a/src/lib.rs": 'mod q;\nmod inner {\n    #[path = "../q_tests.rs"]\n    mod again;\n}\n' });
    without({ "b/src/lib.rs": 'const X: &str = include_str!("../../a/src/q_tests.rs");\n' });
    without({ "b/src/lib.rs": 'const X: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../a/src/q_tests.rs"));\n' });
    without({ "b/src/lib.rs": '#[path = "../../a/src/q.rs"]\nmod q;\n' });
    without({ "a/Cargo.toml": '[[bin]]\npath = "src/q_tests.rs"\n' });
    // The name says test, nothing declares it.
    without({ "a/src/q.rs": "" });
  });
});

describe("the tables follow the sources", () => {
  it("every test that reads or starts files is known, and every reader exists", () => {
    const known = new Set([...OWN_FILES_ONLY, ...READERS.flatMap((r) => r.tests)]);
    for (const t of tests) if (/node:fs|node:child_process|import\.meta\.glob/.test(read(t))) expect(known, t).toContain(t);
    for (const t of READERS.flatMap((r) => r.tests)) expect(tests, t).toContain(t);
    // A file a test names in full brings that test.
    let seen = 0;
    for (const t of tests.filter((x) => x.startsWith("src/"))) for (const m of read(t).matchAll(/new URL\("([^"]+)", import\.meta\.url\)|\brepo\("([^"]+)"\)/g)) {
      const f = m[2] ?? posix.join(posix.dirname(t), m[1]);
      if (!files.includes(f)) continue;
      seen++;
      const { ui } = plan("standard", f);
      expect(ui?.all || ui?.tests?.includes(t), `${t} reads ${f}`).toBe(true);
    }
    expect(seen).toBeGreaterThan(5);
  });
  it("every Rust source built into another package is known to reach it", () => {
    const owner = (f) => [...CRATES.map((c) => [`server/crates/${c}/`, c]), ["server/", "server"], ["src-tauri/", "tauri"], ["tools/sync-bench/client/", "bench"]].find(([d]) => f.startsWith(d))?.[1];
    expect(CRATES).toEqual([...read("server/Cargo.toml").match(/^members = .*$/m)[0].matchAll(/"crates\/(deck-[^"]+)"/g)].map((m) => m[1]).sort());
    let seen = 0;
    for (const f of files.filter((x) => /\.rs$/.test(x) && owner(x) && !x.startsWith("server/vendor/"))) {
      const text = read(f), named = [...text.matchAll(/(?:include_(?:str|bytes)!\(\s*|#\[path\s*=\s*)"((?:\.\.\/)+[^"]+)"/g)].map((m) => posix.join(posix.dirname(f), m[1]));
      // A folder named from the crate's own: every file in it.
      for (const m of text.matchAll(/env!\("CARGO_MANIFEST_DIR"\)\)\s*\.join\("((?:\.\.\/)+[^"]+)"\)/g)) { const at = posix.join(f.slice(0, f.indexOf("/src/")), m[1]); named.push(...files.filter((x) => x === at || x.startsWith(`${at}/`))); }
      for (const target of named) {
        if (owner(target) === owner(f) || !files.includes(target)) continue;
        seen++;
        expect(packagesOf(target), `${target} is in ${f}`).toContain(owner(f));
        // What is only fmt-checked elsewhere is still checked by this package.
        const ids = plan("standard", target).ids;
        expect(ids, target).toContain(["server", "bench"].includes(owner(f)) ? `${owner(f)} check` : `${owner(f)} test`);
      }
    }
    expect(seen).toBeGreaterThan(5);
    for (const f of files.filter((x) => /Cargo\.toml$/.test(x) && owner(x) && !x.startsWith("server/vendor/"))) {
      for (const m of read(f).matchAll(/^[\w-]+ = \{ path = "([^"]+)"/gm)) {
        const target = owner(`${posix.join(posix.dirname(f), m[1])}/`);
        if (target !== owner(f)) expect(packagesOf(`${posix.join(posix.dirname(f), m[1])}/src/lib.rs`), `${f}: ${m[1]}`).toContain(owner(f));
      }
    }
  });
  it("this test runs when what it reads changes", () => {
    for (const f of ["scripts/visual/scenarios.mjs", "scripts/visual/behaviour.mjs", ".github/workflows/build.yml", "src/tree.test.ts", "plugins/slack-tasks/tasks.test.mjs", "server/crates/deck-agent/src/pages.rs", "src-tauri/src/lib.rs", "tools/sync-bench/client/Cargo.toml"]) {
      const { ui } = plan("standard", f);
      expect(ui.all || ui.tests.includes("scripts/check.test.mjs"), f).toBe(true);
    }
    expect(plan("fast", "server/crates/deck-agent/src/pages.rs").left.join()).toContain("scripts/check.test.mjs");
  });
  it("CI: `required` waits for every other job, and no push to stage cancels another", () => {
    const ci = read(".github/workflows/build.yml");
    const jobs = [...ci.slice(ci.indexOf("\njobs:")).matchAll(/^  ([\w-]+):$/gm)].map((m) => m[1]);
    expect(/needs: \[(.+)\]\n/.exec(ci.slice(ci.indexOf("\n  required:")))[1].split(", ").sort()).toEqual(jobs.filter((j) => j !== "required").sort());
    expect(/^  group: (.+)$/m.exec(ci)[1]).toContain("github.ref_name == 'stage' && github.sha");
  });
  it("CI runs every command of full", () => {
    const ci = read(".github/workflows/build.yml").split("\n").map((l) => /^\s*(?:- )?run: (.+)$/.exec(l)?.[1]).filter(Boolean);
    const npm = { version: "npm run version:check", typecheck: "npm run typecheck", ui: "npm test", neutral: "node scripts/neutral.mjs", "neutral test": "node --test scripts/neutral.test.mjs" };
    for (const { id } of plan("full", "README.md").checks) {
      const [p, step] = id.split(" ");
      const has = npm[id] ? (l) => l === npm[id]
        : p === "server" ? (l) => l === (step === "check" ? "cargo check --locked --bin deck-server" : "cargo test --locked -p deck-server --test tasks -- --test-threads=1")
        : p === "bench" ? (l) => l === "cargo check --manifest-path tools/sync-bench/client/Cargo.toml"
        : (l) => l.startsWith(`cargo ${step} `) && (p === "tauri" ? l.includes("--manifest-path src-tauri/Cargo.toml") : l.includes(" $CRATES"));
      expect(ci.some(has), `${id} is not in build.yml`).toBe(true);
    }
    // $CRATES there is the list of the same folder.
    expect(ci).toContain(`echo "CRATES=$(ls crates | sed -n 's/^deck-/-p deck-/p' | tr '\\n' ' ')" >> "$GITHUB_ENV"`);
  });
});

describe("commands", () => {
  it("a module's tests are found by its name; roots take the whole package", () => {
    expect(moduleOf("server/crates/deck-agent/src/node/tests.rs")).toBe("node::");
    expect(moduleOf("server/crates/deck-constructs/src/backup_tests.rs")).toBe("backup::");
    expect(moduleOf("server/crates/deck-agent/src/lib.rs")).toBe(null);
  });
  it("zero tests is a failure, and a choice too narrow is widened", async () => {
    expect(testsRun("running 0 tests\n\nrunning 12 tests\nrunning 1 test\n")).toBe(13);
    const say = (text) => ({ cmd: process.execPath, args: ["-e", `console.log(${JSON.stringify(text)})`], limit: 20_000, tests: "cargo" });
    expect(await runCheck({ steps: [say("running 0 tests")] }, ROOT)).toMatchObject({ result: "FAILED", detail: expect.stringContaining("0 tests ran") });
    expect(await runCheck({ steps: [say("running 0 tests")], otherwise: [say("running 3 tests")] }, ROOT)).toMatchObject({ result: "PASSED", detail: "3 tests" });
    expect(await runCheck({ steps: [{ cmd: "no-such-program-here", args: [], limit: 20_000 }] }, ROOT)).toMatchObject({ result: "INCOMPLETE" });
    // One module of two without a test of its own: the whole package.
    const two = { ...say("running 1 test\ntest pages::tests::a ... ok"), filters: ["pages::", "state::"] };
    expect(await runCheck({ steps: [two] }, ROOT)).toMatchObject({ result: "FAILED" });
    expect(await runCheck({ steps: [{ ...two, filters: ["pages::"] }] }, ROOT)).toMatchObject({ result: "PASSED" });
    expect(commandOf({ id: "deck-agent test", filter: ["state::"] }, ROOT)).toMatchObject({ steps: [{}, { filters: ["state::"] }], otherwise: [{ filters: [] }] });
    expect(commandOf({ id: "ui", related: ["src/api.ts"], tests: [] }, ROOT).otherwise).toBeTruthy();
  });
  it("what hangs is ended with all it started, and says where it was", async () => {
    const dir = mkdtempSync(join(tmpdir(), "deck-check-"));
    const pid = join(dir, "pid"), hang = "setTimeout(() => {}, 60000)";
    const code = `const c = require("node:child_process").spawn(process.execPath, ["-e", ${JSON.stringify(hang)}]); require("node:fs").writeFileSync(${JSON.stringify(pid)}, String(c.pid)); console.log("at step two"); ${hang}`;
    const r = await runCheck({ steps: [{ cmd: process.execPath, args: ["-e", code], limit: 3000 }] }, ROOT);
    expect(r).toMatchObject({ result: "FAILED", detail: expect.stringMatching(/not done after 3 s[\s\S]*at step two/) });
    const alive = () => { try { process.kill(Number(readFileSync(pid, "utf8")), 0); return true; } catch { return false; } };
    await expect.poll(alive, { timeout: 5000 }).toBe(false);
    rmSync(dir, { recursive: true, force: true });
  }, 20_000);
  it("the caller's settings do not reach a check", async () => {
    process.env.DECK_TRIAL = "x";
    const r = await run(process.execPath, ["-p", "process.env.DECK_TRIAL ?? 'none'"], { limit: 20_000 });
    delete process.env.DECK_TRIAL;
    expect(r.out.trim()).toBe("none");
  });
  it("a behaviour run that broke off is no result", () => {
    const end = (out, code = 0, state = "ended") => broken({ out, code, state });
    expect(end("ok   a\n\n1/1 checks passed\n")).toBe(null);
    expect(end("ok   a\nFAIL b\n\n1/2 checks passed\n", 1)).toBe(null);
    for (const [out, code, state] of [["ok   a\nError: browser has been closed\n", 1], ["ok   a\nFAIL b\n", 1], ["ok   a\n", 0], ["ok   a\n\n1/1 checks passed\n", 1], ["", 0], ["ok   a\n", null, "timeout"]]) expect(end(out, code, state), out).toBeTruthy();
  });
  it("a failure the base has too is known, any other is new", () => {
    const tree = linesOf("ok   a: opens\nFAIL b: closes  (1 → 2)\nFAIL c: new one\n"), base = linesOf("ok   a: opens\nFAIL b: closes\nok   d: was here\n");
    expect(judge(tree, base)).toEqual({ known: ["b: closes"], fresh: ["c: new one"], missing: ["d: was here"] });
    expect(judge(tree, new Map([["b: closes", true]])).fresh).toEqual(["b: closes", "c: new one"]);
  });
});

describe("the journal and its report", () => {
  const S = 1000, T0 = Date.UTC(2026, 0, 1);
  let dir;
  beforeEach(() => { dir = mkdtempSync(join(tmpdir(), "deck-journal-")); });
  afterEach(() => rmSync(dir, { recursive: true, force: true }));
  /** A run at made-up times: checks as [id, from, to, { key, result, cache, kind, state }], `to` null for one that never ended. */
  const past = (who, from, to, checks = [], { tree = "t1", ...end } = {}) => {
    let now = T0 + from * S;
    const at = (s) => { now = T0 + s * S; }, r = begin(dir, { mode: "standard", ...who }, { clock: () => now });
    r.begin("prepare").end({ tree });
    for (const [id, a, b, { key = `${id} ${tree}`, result = "PASSED", cache = "miss", kind = "execute", state = "ended" } = {}] of checks) {
      at(a);
      const c = r.begin("check", { id, key, cache });
      if (cache === "hit") { c.end({ result }); continue; }
      const step = c.begin(kind);
      if (b === null) continue;
      at(b); step.end({ state }); c.end({ result });
    }
    if (to !== null) { at(to); r.end({ result: "PASSED", ...end }); }
  };
  const made = (want, now = 1e6) => report(readJournal(dir), want, T0 + now * S);

  it("two runs of 60 s at once are 60 s of the calendar and 120 s added up; nested stages count once", () => {
    past({ task: "1" }, 0, 60, [["ui", 0, 40], ["typecheck", 40, 60]]);
    past({ task: "2" }, 0, 60, [["tauri test", 10, 60, { kind: "compile" }]]);
    const r = made();
    expect(r).toMatchObject({ span: 60 * S, unknown: 0, idle: 0, runs: 2, processes: { calendar: 60 * S, sum: 120 * S, overlap: 60 * S } });
    expect(Object.values(r.kinds).reduce((n, k) => n + k.sum, 0)).toBe(120 * S);
    expect(r.kinds).toMatchObject({ execute: { sum: 60 * S }, compile: { calendar: 50 * S, sum: 50 * S }, other: { sum: 10 * S } });
    expect(made({ task: ["1"] })).toMatchObject({ runs: 1, processes: { sum: 60 * S, overlap: 0 } });
  });
  it("checks beside each other within a run add up, and time spent waiting is told apart", () => {
    let now = T0;
    const r = begin(dir, { task: "1" }, { clock: () => now }), a = r.begin("check", { id: "a", key: "a" }), b = r.begin("check", { id: "b", key: "b" });
    const wa = a.begin("wait", { why: "room on the machine" }), wb = b.begin("wait");
    now += 10 * S; wa.end(); wb.end();
    const ea = a.begin("execute"), eb = b.begin("execute");
    now += 20 * S; ea.end(); eb.end(); a.end({ result: "PASSED" }); b.end({ result: "PASSED" }); r.end({ result: "PASSED" });
    expect(made()).toMatchObject({ idle: 10 * S, processes: { calendar: 30 * S, sum: 60 * S }, kinds: { wait: { calendar: 10 * S, sum: 20 * S }, execute: { calendar: 20 * S, sum: 40 * S } } });
  });
  it("what nobody recorded is unknown, not idle; work and review come from notes", () => {
    past({ task: "1", batch: "b" }, 100, 160, [["ui", 100, 160]]);
    const line = (kind, from, to, more = {}) => JSON.stringify({ kind, task: "1", batch: "b", from: new Date(T0 + from * S).toISOString(), to: (T0 + to * S) / 1000, ...more });
    const file = [line("work", 0, 200), line("review", 300, 350), line("review", 320, 360, { role: "second" }), line("wait", 360, 400), line("review", 500, 600)].join("\r\n");
    for (let i = 0; i < 2; i++) expect(note(dir, ["import", "x"], {}, { input: () => file })).toBe("5 intervals noted");
    const r = made({ batch: "b" });
    expect(r).toMatchObject({ span: 600 * S, unknown: 200 * S, idle: 40 * S, cycles: 2, noted: { work: { sum: 200 * S, withoutChecks: 140 * S }, review: { calendar: 160 * S, sum: 190 * S } } });
    expect(r.unknownShare).toBeCloseTo(1 / 3);
    expect(reportText(r)).toMatch(/unknown +3 min 20 s \(33 %\)/);
    for (const [bad, why] of [["{", "line 1 is not JSON"], [line("sleep", 0, 1), "kind"], [line("work", 2, 1), "times"], [line("work", 1, 2, { task: "a b" }), "task"]]) expect(() => parseNotes(bad)).toThrow(why);
  });
  it("a note is begun and ended by two commands, and one left open is named, not counted", () => {
    let now = T0;
    const clock = () => now, who = { task: "1", role: "critic" };
    note(dir, ["start", "review"], who, { clock });
    expect(() => note(dir, ["start", "review"], who, { clock })).toThrow("is open since");
    expect(() => note(dir, ["end", "review"], { task: "2" }, { clock })).toThrow("no review");
    now += 30 * S;
    note(dir, ["end", "review"], { ...who, result: "remarks" }, { clock });
    note(dir, ["start", "work"], { task: "1" }, { clock });
    expect(made()).toMatchObject({ span: 30 * S, noted: { review: { sum: 30 * S } }, cycles: 1, openNotes: [{ kind: "work" }] });
  });
  it("repeats: which, what they cost, and why", () => {
    past({ task: "1" }, 0, 50, [["ui", 0, 50, { key: "k" }]]);
    past({ task: "2" }, 10, 70, [["ui", 10, 70, { key: "k" }]]);
    past({ task: "1", reason: "a doubt" }, 100, 130, [["ui", 100, 130, { key: "k", cache: "again" }]]);
    past({ task: "1" }, 200, 220, [["ui", 200, 220, { result: "FAILED" }]], { tree: "t2" });
    past({ task: "1" }, 300, 315, [["ui", 300, 315, { key: "k3" }], ["typecheck", 315, 315]], { tree: "t3" });
    past({ task: "1" }, 400, 401, [["ui", 400, 400, { key: "k", cache: "hit" }]]);
    // Another task on other files is no repeat.
    past({ task: "3" }, 500, 510, [["ui", 500, 510]], { tree: "t4" });
    const { repeats, reused, failed } = made();
    expect(repeats).toMatchObject({ count: 4, ms: 125 * S, same: 2, sameMs: 90 * S });
    expect(repeats.worst.map((x) => [x.ms / S, x.why])).toEqual([[60, "the same was running at that time"], [30, "asked for with --again: a doubt"], [20, "the files changed after a pass"], [15, "the files changed after a failure"]]);
    expect(reused).toEqual({ count: 1, saved: 30 * S, unknown: 0 });
    expect(failed).toMatchObject([{ check: "ui", task: "1", ms: 20 * S, timeout: false }]);
  });
  it("a run that was killed shows as unfinished, with a line cut in the middle; a hang by its time limit", () => {
    past({ task: "1" }, 0, null, [["ui", 0, 30], ["tauri test", 30, null, { kind: "compile" }]]);
    past({ task: "2" }, 0, 90, [["deck-agent test", 0, 90, { result: "FAILED", state: "timeout" }]]);
    const [killed] = readJournal(dir).filter((x) => x.events[0].task === "1"), file = join(dir, `${killed.id}.jsonl`);
    writeFileSync(file, `${readFileSync(file, "utf8")}${JSON.stringify({ t: T0 + 50 * S, e: "alive" })}\n{"t":17`);
    const r = made();
    expect(r.unfinished).toEqual([{ run: killed.id, task: "1", state: "unfinished", at: "tauri test, compile", ms: 50 * S }]);
    expect(r.failed).toMatchObject([{ timeout: true }]);
    expect(reportText(r)).toMatch(/UNFINISHED\n  unfinished, 1: last in tauri test, compile/);
    expect(made({}, 60).unfinished[0]).toMatchObject({ state: "running", ms: 60 * S });
    past({ task: "1" }, 100, 130, [["tauri test", 100, 130, { kind: "compile" }]]);
    expect(made().repeats.worst[0].why).toBe("the one before did not end");
  });
  it("is bounded, and keeps no paths", () => {
    for (let i = 0; i < 6; i++) { writeFileSync(join(dir, `${i}.jsonl`), "x".repeat(100)); utimesSync(join(dir, `${i}.jsonl`), (T0 + i * S) / 1000, (T0 + i * S) / 1000); }
    const left = (now, keep) => { tidy(dir, now, { days: 1, files: 99, bytes: 1e6, ...keep }); return readdirSync(dir).sort().map((f) => f[0]).join(""); };
    expect(left(T0, {})).toBe("012345");
    expect(left(T0, { files: 5 })).toBe("12345");
    expect(left(T0, { bytes: 350 })).toBe("345");
    expect(left(T0 + 864e5 + 3.5 * S, {})).toBe("45");
    expect(clean(String.raw`src/a.ts: see /srv/some/thing, D:\work\x and ~/notes`)).toBe("src/a.ts: see (path), (path) and (path)");
    expect([nameOf("#154"), nameOf("a b"), nameOf("/srv/x"), nameOf("")]).toEqual(["154", null, null, null]);
  });
});

describe("a result belongs to one state of the files", () => {
  let dir;
  const git = (...a) => execFileSync("git", ["-c", "user.name=a", "-c", "user.email=a@example.com", ...a], { cwd: dir, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim();
  const put = (f, text) => { mkdirSync(dirname(join(dir, f)), { recursive: true }); writeFileSync(join(dir, f), text); };
  const check = (...a) => { const r = spawnSync(process.execPath, [join(dir, "scripts/check.mjs"), ...a], { cwd: dir, encoding: "utf8", env: { ...process.env, DECK_CHECK_TASK: "7", DECK_CHECK_BATCH: "not a name" } }); return { code: r.status, last: r.stdout.trim().split("\n").at(-1), out: r.stdout + r.stderr }; };
  // The version check of this small repository is a stub, so a whole run takes no time.
  const stub = "scripts/sync-version.mjs";
  beforeAll(() => {
    dir = mkdtempSync(join(tmpdir(), "deck-check-"));
    for (const f of ["scripts/check.mjs", "scripts/check"]) cpSync(join(ROOT, f), join(dir, f), { recursive: true });
    put(stub, ""); put("scripts/neutral.mjs", ""); put("docs/a.md", "a\n"); put("docs/b.md", "one\ntwo\nthree\n"); put(".gitignore", "node_modules/\n");
    git("init", "-q"); git("add", "-A"); git("commit", "-qm", "one");
  });
  afterAll(() => rmSync(dir, { recursive: true, force: true }));

  it("counts new, changed, gone and renamed files; a commit changes nothing", () => {
    const base = git("rev-parse", "HEAD");
    expect(changesOf(dir, base, treeOf(dir))).toEqual([]);
    put("docs/a.md", "b\n"); put("docs/new.md", "n\n"); renameSync(join(dir, "docs/b.md"), join(dir, "docs/c.md"));
    const before = git("status", "--porcelain"), tree = treeOf(dir);
    expect(changesOf(dir, base, tree)).toEqual([{ path: "docs/a.md", deleted: false }, { path: "docs/b.md", deleted: true }, { path: "docs/c.md", deleted: false }, { path: "docs/new.md", deleted: false }]);
    expect(git("status", "--porcelain")).toBe(before);
    git("add", "-A"); git("commit", "-qm", "two");
    expect(treeOf(dir)).toBe(tree);
  });
  it("sees an edit of the same size within the same moment, and runs through a link", () => {
    const at = new Date("2026-01-01T00:00:00Z"), file = join(dir, "docs/same.md");
    put("docs/same.md", "aaaa\n"); utimesSync(file, at, at);
    git("add", "-A"); utimesSync(join(dir, ".git/index"), at, at);
    const before = treeOf(dir);
    put("docs/same.md", "bbbb\n"); utimesSync(file, at, at);
    expect(treeOf(dir)).not.toBe(before);
    rmSync(file); git("add", "-A");
    const link = `${dir}-link`;
    symlinkSync(dir, link, "junction");
    try { expect(spawnSync(process.execPath, [join(link, "scripts/check.mjs"), "nonsense"]).status).toBe(2); } finally { rmSync(link); }
  });
  it("is used again for the same files only, and a failure is not a pass", () => {
    expect(check("run", "standard", "--base", "HEAD")).toMatchObject({ code: 3, last: expect.stringContaining("INCOMPLETE nothing changed") });
    put(stub, "// 1\n");
    expect(check("run", "standard", "--base", "HEAD")).toMatchObject({ code: 0, last: expect.stringContaining("PASSED, 0 of 2 reused") });
    expect(check("run", "standard", "--base", "HEAD").last).toContain("PASSED, 1 of 2 reused");
    expect(check("run", "standard", "--base", "HEAD", "--again").last).toContain("0 of 2 reused");
    // The edit after a review.
    put(stub, "// 2\n");
    expect(check("run", "standard", "--base", "HEAD").last).toContain("PASSED, 0 of 2 reused");
    put(stub, "console.log('no match'); process.exit(1);\n");
    const bad = check("run", "standard", "--base", "HEAD");
    expect(bad).toMatchObject({ code: 1, last: expect.stringContaining("FAILED, 0 of 2") });
    expect(bad.out).toContain("no match");
    put(stub, `import { appendFileSync } from "node:fs"; appendFileSync("docs/a.md", "x");\n`);
    expect(check("run", "standard", "--base", "HEAD")).toMatchObject({ code: 3, last: expect.stringContaining("the files changed during the run") });
    expect(check("run", "nonsense").code).toBe(2);
  }, 60_000);
  it("a branch remembers where its task began and what passed last; what is checked is the whole task", () => {
    put(stub, ""); git("add", "-A"); git("commit", "-qm", "three");
    // Neither a record nor origin/stage: everything, never nothing.
    const wide = check("plan", "standard");
    expect(wide.out).toContain("the base is unknown (no origin/stage), so everything is checked");
    expect(wide.out).toContain("tauri test");
    put("src/ui/a.css", "");
    expect(check("plan", "visual").out).toContain("cannot run here: the base is unknown");
    rmSync(join(dir, "src"), { recursive: true });
    expect(check("start").code).toBe(2);
    git("checkout", "-qb", "task");
    expect(check("start", "--base", "HEAD").last).toContain("the task of task began at");
    const began = git("rev-parse", "HEAD");
    put(stub, "// 3\n"); git("add", "-A"); git("commit", "-qm", "four");
    // Asked again, or with stage further on, it stays.
    git("update-ref", "refs/remotes/origin/stage", "HEAD");
    expect(check("start").last).toContain("as recorded before");
    expect(check("run", "standard").out).toMatch(new RegExp(`1 files changed from ${began.slice(0, 10)} [\\s\\S]*PASSED`));
    // After the review: the new edit is shown, both are checked.
    put("docs/a.md", "after the review\n"); rmSync(join(dir, "docs/new.md"));
    const after = check("plan", "standard").out;
    expect(after).toContain(`3 files changed from ${began.slice(0, 10)}`);
    expect(after).toMatch(/which passed .*: 2 files changed\n {2}docs\/a\.md\n {2}docs\/new\.md \(gone\)/);
    expect(after).toContain(`because ${stub}`);
    // A merge brings its files into the task.
    git("add", "-A"); git("commit", "-qm", "five"); git("checkout", "-qb", "other", began); put("docs/other.md", "o\n"); git("add", "-A"); git("commit", "-qm", "six"); git("checkout", "-q", "task"); git("merge", "-q", "--no-edit", "other");
    expect(check("plan", "standard").out).toContain(`4 files changed from ${began.slice(0, 10)}`);
    // Against another base less may have been checked: that is not remembered.
    expect(check("run", "standard", "--base", "other").last).toContain("PASSED");
    expect(check("plan", "standard").out).toContain(": 3 files changed\n");
    git("config", "branch.task.deck-base", "1".repeat(40));
    expect(check("plan", "standard").out).toContain("recorded by start, is gone), so everything is checked");
    expect(check("start").code).toBe(2);
    git("checkout", "-q", "other"); git("branch", "-qD", "task"); git("checkout", "-qb", "task");
    expect(check("plan", "standard").out).toContain("where the branch left origin/stage");
  }, 60_000);
  it("each run is in the journal, also one that is ended from outside", async () => {
    const all = () => JSON.parse(check("report", "--task", "7", "--json").out), before = all();
    expect(before.runs).toBeGreaterThan(5);
    expect(before.failed.map((x) => x.check)).toContain("version");
    expect(Object.keys(before.repeats.reasons)).toContain("asked for with --again");
    expect(before.reused.count).toBe(1);
    expect(check("report", "--task", "8").code).toBe(3);
    put(stub, "console.error(1); setTimeout(() => {}, 60000);\n");
    const child = spawn(process.execPath, [join(dir, "scripts/check.mjs"), "run", "standard", "--base", "HEAD", "--task", "9"], { cwd: dir, stdio: "ignore" }), ended = new Promise((r) => child.once("close", r));
    const nine = () => JSON.parse(check("report", "--task", "9", "--json").out);
    await expect.poll(() => nine().unfinished[0]?.at, { timeout: 20_000 }).toBe("version, execute");
    child.kill();
    await ended;
    // Windows ends a process without telling it.
    expect(nine().unfinished[0].state).toBe(process.platform === "win32" ? "running" : "CANCELLED");
    const kept = readJournal(join(dir, ".git/deck-journal")).map((x) => JSON.stringify(x)).join();
    expect(kept).not.toContain(dir);
    expect(kept).not.toContain("not a name");
    expect(kept).not.toContain("no match");
    for (const bad of [["note", "start", "sleep"], ["note", "start", "work", "--task", "a b"], ["report", "--since", "soon"], ["run", "fast", "--reason", "x"]]) expect(check(...bad).code, bad.join(" ")).toBe(2);
    expect(check("note", "start", "work").code).toBe(0);
    expect(check("note", "end", "work", "--result", "done").code).toBe(0);
  }, 60_000);
  it("the packages must be the locked ones", () => {
    const lock = { packages: { "": {}, "node_modules/a": { version: "1.0.0" }, "node_modules/b": { version: "1.0.0", optional: true } } };
    put("package-lock.json", JSON.stringify(lock));
    expect(packagesFault(dir)).toContain("missing");
    put("node_modules/.package-lock.json", JSON.stringify({ packages: { "node_modules/a": { version: "1.0.0" } } }));
    expect(packagesFault(dir)).toBe(null);
    put("node_modules/.package-lock.json", JSON.stringify({ packages: { "node_modules/a": { version: "0.9.0" } } }));
    expect(packagesFault(dir)).toContain("npm ci");
  });
});
