import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, posix } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { changesOf, commandOf, packagesFault, runCheck, testsRun, treeOf } from "./check.mjs";
import { run } from "./check/run.mjs";
import { CRATES, LOOK_SAMPLE, OWN_FILES_ONLY, READERS, moduleOf, packagesOf, screensOf, select } from "./check/select.mjs";
import { broken, judge, linesOf } from "./check/visual.mjs";
import { scenarios } from "./visual/scenarios.mjs";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
// A checkout may have CRLF.
const read = (f) => readFileSync(join(ROOT, f), "utf8").replace(/\r\n/g, "\n");
const files = execFileSync("git", ["ls-files", "--cached", "--others", "--exclude-standard"], { cwd: ROOT, encoding: "utf8", maxBuffer: 1e8 }).trim().split("\n").filter((f) => existsSync(join(ROOT, f)));
const tests = files.filter((f) => /^(src\/.*\.test\.ts|plugins\/.*\.test\.mjs|scripts\/check\.test\.mjs)$/.test(f));
const plan = (mode, ...paths) => {
  const p = select(mode, paths.map((x) => (typeof x === "string" ? { path: x } : x)), tests);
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

describe("a result belongs to one state of the files", () => {
  let dir;
  const git = (...a) => execFileSync("git", ["-c", "user.name=a", "-c", "user.email=a@example.com", ...a], { cwd: dir, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim();
  const put = (f, text) => { mkdirSync(dirname(join(dir, f)), { recursive: true }); writeFileSync(join(dir, f), text); };
  const check = (...a) => { const r = spawnSync(process.execPath, [join(dir, "scripts/check.mjs"), ...a], { cwd: dir, encoding: "utf8" }); return { code: r.status, last: r.stdout.trim().split("\n").at(-1), out: r.stdout + r.stderr }; };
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
