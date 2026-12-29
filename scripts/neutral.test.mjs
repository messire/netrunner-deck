// node --test scripts/neutral.test.mjs
// Everything here is made up. Values that a rule finds are put together from parts, so that the check
// stays quiet about this file.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { after, test } from "node:test";
import { fileURLToPath } from "node:url";
import { EXCEPTIONS, readWords, RULES } from "./neutral.mjs";

const script = fileURLToPath(new URL("./neutral.mjs", import.meta.url));
const repo = dirname(dirname(script));
const base = mkdtempSync(join(tmpdir(), "neutral-"));
after(() => rmSync(base, { recursive: true, force: true, maxRetries: 5 }));

const SECRET = "Zorblax Inc", LIST = "# made up\nzorblax inc\n";
const MAIL = "kim@" + "zorblax-mail.com";
const clean = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(GITHUB_|GIT_|NEUTRAL_|DECK_)/.test(k)));
let count = 0;
const put = (dir, path, text) => { mkdirSync(dirname(join(dir, path)), { recursive: true }); writeFileSync(join(dir, path), text); return join(dir, path); };

function newRepo() {
  const dir = join(base, `repo${++count}`);
  mkdirSync(dir);
  const git = (...args) => {
    const r = spawnSync("git", ["-c", "user.name=octo", "-c", "user.email=octo@example.com", "-c", "commit.gpgsign=false", "-c", "core.autocrlf=false", ...args], { cwd: dir, encoding: "utf8", env: clean });
    assert.equal(r.status, 0, r.stderr);
    return r.stdout.trim();
  };
  const commit = (message, files = {}) => {
    for (const [p, t] of Object.entries(files)) put(dir, p, t);
    git("add", "-A"); git("commit", "-q", "--allow-empty", "-m", message);
    return git("rev-parse", "HEAD");
  };
  git("init", "-q", "-b", "work");
  return { dir, git, commit };
}
const listFile = (text) => put(base, `list${++count}.txt`, text);
function run(dir, args = [], env = {}) {
  const r = spawnSync(process.execPath, [script, ...args], { cwd: dir, encoding: "utf8", env: { ...clean, HOME: base, USERPROFILE: base, ...env } });
  const out = r.stdout + r.stderr;
  assert.doesNotMatch(out, /zorblax/i, "the value is in the output");
  return { code: r.status, out };
}
const ci = (event, body, env = {}) => ({
  GITHUB_ACTIONS: "true", GITHUB_EVENT_NAME: event, GITHUB_EVENT_PATH: put(base, `event${++count}.json`, JSON.stringify(body)),
  NEUTRAL_WORDS: Buffer.from(LIST).toString("base64"), ...env,
});
const pull = (title = "A change", from = "acme/shop") => ({ pull_request: { title, body: null, head: { repo: { full_name: from } }, base: { repo: { full_name: "acme/shop" } } } });

test("each shape is found without its text, and its made-up twin passes", () => {
  const cases = {
    "home path": ["/home/" + "kimberly/x", "/home/me/x"],
    "e-mail address": [MAIL, "dev@box.example.com git@github.com icon@2x.png"],
    "private address": ["192.168." + "7.31", "192.0.2.7 10.11.1"],
    "chat link": ["https://claude.ai/" + "code/session_0abc", "https://claude.ai/code"],
    "tracker or Slack link": ["https://acme." + "slack.com/archives/C0123", "https://slack.com"],
  };
  assert.deepEqual(Object.keys(cases), RULES.map((r) => r.name));
  const { dir } = newRepo();
  for (const [rule, [bad, good]] of Object.entries(cases)) {
    const r = run(dir, ["--files", put(base, "bad.md", `one\n${bad}\n`)]);
    assert.equal(r.code, 1, rule);
    assert.match(r.out, new RegExp(`bad\\.md:2 ${rule}`));
    assert.ok(!r.out.includes(bad));
    assert.equal(run(dir, ["--files", put(base, "good.md", good)]).code, 0, rule);
  }
  assert.equal(run(dir, ["--files", put(base, "win.md", "C:" + "\\Users\\kimberly\\x")]).code, 1);
});

test("a listed name is found in any spelling, and only whole", () => {
  const { dir } = newRepo(), list = listFile(LIST);
  for (const t of [SECRET, "ZORBLAX_INC", "x/zorblax-inc.git", "zorblax\n  inc"]) {
    const r = run(dir, ["--words", list, "--files", put(base, "t.md", t)]);
    assert.equal(r.code, 1, t);
    assert.match(r.out, /names: fail, 1 matches \(--where/);
    assert.doesNotMatch(r.out, /t\.md/);
  }
  assert.match(run(dir, ["--where", "--words", list, "--files", put(base, "t.md", `\n${SECRET}`)]).out, /t\.md:2/);
  assert.equal(run(dir, ["--words", list, "--files", put(base, "t.md", "zorblax incident, azorblax inc")]).code, 0);
});

test("file name, message, and a line that was added and removed again", () => {
  const list = listFile(LIST);
  const at = (make) => { const r = newRepo(); r.commit("start", { "a.txt": "a\n" }); r.git("update-ref", "refs/remotes/origin/stage", "HEAD"); make(r); return run(r.dir, ["--where", "--words", list]); };
  assert.equal(at((r) => r.commit("fine", { "b.txt": "b\n" })).code, 0);
  const name = at((r) => r.commit("x", { "docs/zorblax-inc.md": "b\n" }));
  assert.equal(name.code, 1);
  assert.match(name.out, /a file whose name is not shown/);
  const message = at((r) => r.commit(`for ${SECRET}`));
  assert.equal(message.code, 1);
  assert.match(message.out, /commit \w+, message:1/);
  const line = at((r) => { r.commit("x", { "a.txt": `a\nb\n${SECRET}\n` }); r.commit("y", { "a.txt": "a\n" }); });
  assert.equal(line.code, 1);
  assert.match(line.out, /commit \w+, a\.txt:3/);
  assert.equal(at((r) => put(r.dir, "new.txt", SECRET)).code, 1, "a file that is not added yet");
});

test("a line that only a merge brings in is read", () => {
  const r = newRepo();
  r.commit("start", { "a.txt": "a\n" }); r.git("update-ref", "refs/remotes/origin/stage", "HEAD");
  r.git("checkout", "-q", "-b", "side"); r.commit("side", { "a.txt": "side\n" });
  r.git("checkout", "-q", "work"); r.commit("mine", { "a.txt": "mine\n" });
  r.git("merge", "-q", "-s", "ours", "--no-commit", "side");
  r.commit("merge", { "a.txt": `${SECRET}\n` });
  r.commit("repair", { "a.txt": "a\n" });
  assert.equal(run(r.dir, ["--words", listFile(LIST)]).code, 1);
});

test("an exemption covers one path only", () => {
  const list = listFile("zorblax inc => server/NOTICE\n");
  const r = newRepo();
  r.commit("x", { "server/NOTICE": SECRET });
  const ok = run(r.dir, ["--words", list]);
  assert.equal(ok.code, 0);
  assert.match(ok.out, /exemptions used: 1/);
  r.git("mv", "server/NOTICE", "server/ORIGIN");
  const moved = run(r.dir, ["--words", list]);
  assert.equal(moved.code, 1);
  assert.match(moved.out, /exemptions for files that are not here: 1/);
});

test("the list: none, empty, short, signs of a RegExp, inside the repository", () => {
  const { dir, commit } = newRepo();
  commit("start", { "a.txt": "a.b(c) axb(c)\n" });
  assert.match(run(dir).out, /OPEN: names are not checked/);
  assert.match(run(dir, ["--words", listFile("# nothing\n")]).out, /OPEN: names are not checked/);
  const short = run(dir, ["--words", listFile("fine name\nqzj\n")]);
  assert.equal(short.code, 2);
  assert.match(short.out, /lines 2/);
  assert.doesNotMatch(short.out, /qzj/);
  assert.equal(run(dir, ["--words", listFile("zz(c)+[\n")]).code, 0);
  assert.equal(readWords("ab(c)*d").list[0].re.test("x ab(c)*d"), true);
  assert.equal(run(dir, ["--words", join(base, "zorblax-none.txt")]).code, 2);
  assert.match(run(dir, ["--words", put(dir, "list.txt", LIST)]).out, /inside the repository/);
  assert.equal(run(dir, ["--zorblax"]).code, 2);
  assert.equal(run(dir, ["--rev", "zorblax"]).code, 2);
});

test("--rev reads that tree, not the working one", () => {
  const r = newRepo();
  const bad = r.commit("x", { "a.txt": SECRET, "b.txt": "привет\n" });
  r.git("update-ref", "refs/remotes/origin/stage", "HEAD");
  r.commit("y", { "a.txt": "a\n" });
  const list = listFile(LIST);
  assert.equal(run(r.dir, ["--words", list]).code, 0);
  const old = run(r.dir, ["--where", "--rev", bad, "--words", list]);
  assert.equal(old.code, 1);
  assert.match(old.out, /a\.txt:1/);
});

test("CI says one word about names", () => {
  const r = newRepo();
  r.commit("start", { "a.txt": "a\n" });
  r.git("update-ref", "refs/remotes/origin/stage", "HEAD");
  assert.match(run(r.dir, [], ci("pull_request", pull())).out, /^names: pass$/m);
  for (const env of [ci("pull_request", pull(`Fix ${SECRET}`)), ci("pull_request", pull(), { GITHUB_HEAD_REF: "zorblax-inc" })]) assert.equal(run(r.dir, [], env).code, 1);
  r.commit("x", { "a.txt": SECRET });
  const bad = run(r.dir, [], ci("pull_request", pull()));
  assert.equal(bad.code, 1);
  assert.match(bad.out, /^names: fail$/m);
  assert.doesNotMatch(bad.out, /a\.txt|match/);
  assert.equal(run(r.dir, ["--where"], ci("pull_request", pull())).code, 2);
});

test("CI without the list is incomplete, and red once the list is expected", () => {
  const { dir, commit } = newRepo();
  commit("start", { "a.txt": "a\n" });
  const none = (more, body = pull()) => run(dir, [], ci("pull_request", body, { NEUTRAL_WORDS: "", ...more }));
  const open = none({});
  assert.equal(open.code, 0);
  assert.match(open.out, /^names: incomplete$/m);
  assert.match(open.out, /::warning::/);
  assert.equal(none({ NEUTRAL_EXPECTED: "1" }).code, 2);
  assert.equal(none({ NEUTRAL_EXPECTED: "1" }, pull("A change", "someone/shop")).code, 0);
  for (const broken of ["zorblax inc", "enp6", "/////w==", Buffer.from("# empty\n").toString("base64")]) assert.equal(none({ NEUTRAL_WORDS: broken }).code, 2, broken);
});

test("what is published already does not make a later run red", () => {
  const r = newRepo();
  r.commit("start", { "a.txt": "a\n" }); r.git("update-ref", "refs/remotes/origin/main", "HEAD");
  const old = r.commit(`for ${SECRET}`); r.git("update-ref", "refs/remotes/origin/stage", "HEAD");
  assert.equal(run(r.dir, [], ci("pull_request", pull())).code, 0, "stage -> main");
  const push = (before, ref = "refs/heads/stage") => ci("push", { before }, { GITHUB_REF: ref });
  // After a push origin/stage is the new tip already.
  r.commit("fine"); r.git("update-ref", "refs/remotes/origin/stage", "HEAD");
  assert.equal(run(r.dir, [], push(old)).code, 0);
  const good = r.git("rev-parse", "HEAD");
  r.commit(`again ${SECRET}`); r.git("update-ref", "refs/remotes/origin/stage", "HEAD");
  assert.equal(run(r.dir, [], push(good)).code, 1);
  assert.equal(run(r.dir, [], push(good, "refs/heads/main")).code, 0, "on main only the tree");
});

test("before of zeros: the known commits of this repository are not read again", () => {
  const known = /BASELINE = "(\w{40})"/.exec(readFileSync(script, "utf8"))[1];
  const zeros = "0".repeat(40), r = newRepo();
  r.commit(`for ${SECRET}`);
  assert.equal(run(r.dir, [], ci("push", { before: zeros }, { GITHUB_REF: "refs/heads/stage" })).code, 1, "without the baseline every commit is read");
  if (spawnSync("git", ["cat-file", "-e", known], { cwd: repo }).status !== 0) return; // a shallow clone
  const out = run(repo, [], ci("push", { before: zeros }, { GITHUB_REF: "refs/heads/stage" })).out;
  const all = Number(spawnSync("git", ["rev-list", "--count", "HEAD", "--not", known], { cwd: repo, encoding: "utf8" }).stdout);
  assert.ok(Number(/(\d+) new commits/.exec(out)[1]) <= all);
});

test("the repository passes the shape rules, and every exception is still needed", () => {
  const r = run(repo, ["--rev", "HEAD"]);
  if (!/shallow/.test(r.out)) assert.equal(r.code, 0, r.out);
  for (const [path, rule] of EXCEPTIONS) assert.match(readFileSync(join(repo, path), "utf8"), new RegExp(RULES.find((x) => x.name === rule).re.source, "i"), path);
  for (const p of ["server/NOTICE", "LICENSE"]) assert.ok(readFileSync(join(repo, p), "utf8").length);
});
