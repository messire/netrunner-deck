/** The visual check: behaviour and pictures of the tree beside those of its base, served from a worktree of it. */
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { run, serve } from "./run.mjs";
import { LOOKS, LOOK_SAMPLE } from "./select.mjs";

const CHROMES = ["/usr/bin/google-chrome", "/usr/bin/chromium", "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", ...["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].flatMap((v) => (process.env[v] ? [join(process.env[v], "Google/Chrome/Application/chrome.exe"), join(process.env[v], "Microsoft/Edge/Application/msedge.exe")] : []))];

/** The lines of behaviour.mjs: name → passed. */
export const linesOf = (out) => new Map([...out.matchAll(/^(ok  |FAIL) (.+?)(?:  \(.*\))?$/gm)].map((m) => [m[2], m[1] === "ok  "]));

/** Why a run of behaviour.mjs is no result; null when it went to its end and its failures, if any, have names. */
export function broken({ state, code, out }) {
  const lines = linesOf(out), failed = [...lines.values()].includes(false);
  if (state !== "ended") return state;
  if (!lines.size || !/^\d+\/\d+ checks passed$/m.test(out)) return `exit ${code}, it did not reach its end`;
  return code === (failed ? 1 : 0) ? null : `exit ${code}`;
}

/** A failure the base has too is known; one that passes there, or that the base does not have, is new. Checks of the base that did not run here are missing. */
export function judge(tree, base) {
  const failed = [...tree].filter(([, ok]) => !ok).map(([n]) => n);
  return { known: failed.filter((n) => base?.get(n) === false), fresh: failed.filter((n) => base?.get(n) !== false), missing: [...(base ?? [])].filter(([n]) => !tree.has(n)).map(([n]) => n) };
}

/** → { result: "PASSED" | "FAILED" | "INCOMPLETE", detail, open: [text], runMs } */
export async function visual({ root, base, screens, log }) {
  const chrome = process.env.CHROME_PATH || CHROMES.find(existsSync);
  if (!chrome || !existsSync(chrome)) return { result: "INCOMPLETE", detail: "no Chrome: set CHROME_PATH", open: [] };
  const git = (...a) => execFileSync("git", a, { cwd: root, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"], windowsHide: true });
  if (git("show", `${base}:package-lock.json`).replace(/\r/g, "") !== readFileSync(join(root, "package-lock.json"), "utf8").replace(/\r/g, "")) return { result: "INCOMPLETE", detail: "the base has other packages: compare by hand (scripts/visual/README.md)", open: [] };
  // Inside the tree, so that it finds the tree's node_modules; .local/ is ignored by git.
  const at = join(root, ".local/visual-base"), out = join(root, ".local/visual");
  const drop = () => { try { git("worktree", "remove", "--force", at); } catch { /* there is none */ } };
  drop();
  rmSync(out, { recursive: true, force: true });
  mkdirSync(out, { recursive: true });
  const servers = [], open = [], from = performance.now();
  const done = (result, detail) => ({ result, detail, open, runMs: performance.now() - from });
  const script = (name, args, limit) => run(process.execPath, [join(root, "scripts/visual", name), ...args], { cwd: root, limit });
  try {
    git("worktree", "add", "--detach", at, base);
    for (const dir of [root, at]) servers.push(await serve([join(root, "scripts/visual/serve.mjs"), dir], { cwd: root, env: { DECK_BUILD_COMMIT: "visual" }, limit: 60_000 }));
    const [here, there] = servers.map((s) => s.url);

    const only = screens.behaviour ? ["--only", screens.behaviour.join(",")] : [];
    const behave = (url) => script("behaviour.mjs", ["--url", url, "--chrome", chrome, ...only], 15 * 60_000);
    log("behaviour of the tree");
    const mine = await behave(here), tree = linesOf(mine.out);
    const fault = broken(mine);
    if (fault) return done("FAILED", `behaviour.mjs: ${fault}\n${mine.out.trim().split("\n").slice(-40).join("\n")}`);
    let verdict = judge(tree, null);
    if (verdict.fresh.length) {
      log(`behaviour of the base, for ${verdict.fresh.length} failed`);
      verdict = judge(tree, linesOf((await behave(there)).out));
      for (const n of verdict.known) open.push(`fails on the base too: ${n}`);
      const bad = [...verdict.fresh.map((n) => `new: ${n}`), ...verdict.missing.map((n) => `did not run, does on the base: ${n}`)];
      if (bad.length) return done("FAILED", bad.join("\n"));
    }

    const names = (await script("capture.mjs", ["--list"], 60_000)).out.trim().split(/\s+/);
    const wanted = screens.scenarios ? names.filter(screens.scenarios) : names;
    for (const look of screens.all ? LOOKS : LOOKS.slice(0, 1)) {
      const id = look ? `${look.theme}-${look.mode}` : "default";
      const shots = look ? LOOK_SAMPLE.filter((n) => names.includes(n)) : wanted;
      // The scenarios find things by Netrunner's words; a theme may bring others.
      const extra = ["--dpr", "1", "--chrome", chrome, "--only", shots.join(","), ...(look ? ["--appearance", JSON.stringify({ lexicon: "netrunner", ...look })] : [])];
      const dir = (side) => join(out, `${id}-${side}`);
      log(`${shots.length} pictures, ${id}`);
      for (const [side, url] of [["base", there], ["tree", here]]) {
        const r = await script("capture.mjs", ["--url", url, "--out", dir(side), ...extra], 15 * 60_000);
        if (r.code === 0) continue;
        const what = `pictures of the ${side}, ${id}: ${r.state === "ended" ? `exit ${r.code}` : r.state}`;
        if (side === "tree") return done("FAILED", `${what}\n${r.out.trim().split("\n").slice(-20).join("\n")}`);
        open.push(what);
      }
      const report = join(out, `${id}.md`);
      const r = await script("compare.mjs", [dir("base"), dir("tree"), "--report", report], 5 * 60_000);
      if (r.code !== 0) open.push(`the look differs from the base (${id}), look at it: ${report}`);
    }
    return done("PASSED", `${tree.size} checks of behaviour`);
  } finally {
    await Promise.all(servers.map((s) => s.stop()));
    drop();
  }
}
