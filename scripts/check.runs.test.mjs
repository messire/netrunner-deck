/** What scripts/check.mjs does when it runs, with processes and repositories of its own; the choice, and what it is proven by, is in check.test.mjs. */
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, renameSync, rmSync, symlinkSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { changesOf, commandOf, packagesFault, runCheck, testsRun, treeOf } from "./check.mjs";
import { read as readJournal } from "./check/journal.mjs";
import { run } from "./check/run.mjs";
import { moduleOf } from "./check/select.mjs";
import { turn } from "./check/turn.mjs";
import { broken, judge, linesOf } from "./check/visual.mjs";

const ROOT = fileURLToPath(new URL("..", import.meta.url));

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
  describe("two worktrees and one check", () => {
    // The version check of the small repository: counts how often it really ran, tells its pid, waits for a file, then ends as told.
    const say = join(tmpdir(), `deck-turn-${process.pid}`), other = () => `${dir}-other`;
    let made = 0;
    const slow = (end = "") => `// ${++made}\nimport { appendFileSync, existsSync } from "node:fs"; appendFileSync(${JSON.stringify(say)}, process.pid + "\\n"); while (!existsSync(${JSON.stringify(`${say}-go`)})) await new Promise((r) => setTimeout(r, 20)); ${end}\n`;
    const ran = () => { try { return readFileSync(say, "utf8").trim().split("\n").length; } catch { return 0; } };
    const start = (at, ...more) => {
      const child = spawn(process.execPath, [join(at, "scripts/check.mjs"), "run", "standard", "--base", "HEAD~1", "--task", "2w", ...more], { cwd: at }), p = { child, out: "" };
      for (const s of [child.stdout, child.stderr]) s.on("data", (d) => { p.out += d; });
      p.over = new Promise((r) => child.once("close", (code) => r(code)));
      return p;
    };
    const both = async (...more) => {
      const a = start(dir, ...more);
      await expect.poll(ran, { timeout: 20_000 }).toBeGreaterThan(0);
      const b = start(other(), ...more);
      await expect.poll(() => b.out, { timeout: 20_000 }).toContain("waiting for its end");
      return [a, b];
    };
    const go = () => writeFileSync(`${say}-go`, "");
    const commit = (text) => { for (const f of [say, `${say}-go`]) rmSync(f, { force: true }); git("reset", "-q", "--hard"); git("clean", "-fdq"); put(stub, text); git("add", "-A"); git("commit", "-qm", "slow"); execFileSync("git", ["checkout", "-q", "--detach", git("rev-parse", "HEAD")], { cwd: other(), stdio: "ignore" }); };
    beforeAll(() => { git("add", "-A"); git("commit", "-qm", "before", "--allow-empty"); git("worktree", "add", "-q", "--detach", other()); });
    afterAll(() => { git("worktree", "remove", "--force", other()); git("reset", "-q", "--hard"); for (const f of [say, `${say}-go`]) rmSync(f, { force: true }); });

    it.runIf(process.platform !== "darwin")("run it once, and both have the result; --again runs it again", async () => {
      commit(slow());
      const [a, b] = await both();
      go();
      expect([await a.over, await b.over, ran()]).toEqual([0, 0, 1]);
      expect(b.out).toMatch(/reused, passed/);
      const r = JSON.parse(check("report", "--task", "2w", "--json").out);
      expect(r).toMatchObject({ reused: { count: 1 }, repeats: { count: r.checks.neutral.ran - 1 } });
      expect(r.kinds.wait.sum).toBeGreaterThan(0);
      // Doubted by two at once: one after the other, each for itself.
      rmSync(say); rmSync(`${say}-go`);
      const [c, d] = await both("--again");
      go();
      expect([await c.over, await d.over, ran()]).toEqual([0, 0, 2]);
    }, 60_000);
    it.runIf(process.platform !== "darwin")("a failure is a failure for both, and is not kept", async () => {
      commit(slow('console.log("it broke"); process.exit(1);'));
      const [a, b] = await both();
      go();
      expect([await a.over, await b.over, ran()]).toEqual([1, 1, 1]);
      expect(b.out).toMatch(/FAILED, as the other run found[\s\S]*it broke/);
      expect(await start(other()).over).toBe(1);
      expect(ran()).toBe(2);
    }, 60_000);
    it.runIf(process.platform !== "darwin")("who waits may go, and takes over from one that was killed", async () => {
      commit(slow());
      const [a, b] = await both(), c = start(other());
      await expect.poll(() => c.out, { timeout: 20_000 }).toContain("waiting for its end");
      b.child.kill(); await b.over;
      expect(a.child.exitCode).toBe(null);
      a.child.kill("SIGKILL"); await a.over;
      await expect.poll(ran, { timeout: 20_000 }).toBe(2);
      go();
      expect(await c.over).toBe(0);
      expect(c.out).not.toContain("reused, passed");
    }, 60_000);
    it.runIf(process.platform !== "darwin")("a result whose files changed meanwhile is neither kept nor passed on", async () => {
      commit(slow());
      const [a, b] = await both();
      put("docs/a.md", "during\n");
      go();
      expect([await a.over, await b.over, ran()]).toEqual([3, 0, 2]);
      expect(a.out).toContain("not kept: what it rests on changed meanwhile");
    }, 60_000);
  });
  it("INCOMPLETE is passed on as INCOMPLETE, and a word that nobody said is none", async () => {
    const name = `test ${process.pid}`, mine = await turn(name);
    let waits = 0;
    const others = [turn(name, () => waits++), turn(name, () => waits++)];
    await expect.poll(() => waits).toBe(process.platform === "darwin" ? 0 : 2);
    if (process.platform === "darwin") return;
    await mine.end({ result: "INCOMPLETE", detail: "cargo is not here" });
    expect(await Promise.all(others)).toEqual([{ said: { result: "INCOMPLETE", detail: "cargo is not here" } }, { said: { result: "INCOMPLETE", detail: "cargo is not here" } }]);
    const again = await turn(name), waiting = turn(name);
    await again.end();
    expect(await waiting).toEqual({ said: null });
  });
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
