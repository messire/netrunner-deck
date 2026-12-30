/** Runs one command with a time limit and ends all it started when the limit passes. */
import { spawn } from "node:child_process";

const alive = new Set();
/** Windows: Node starts children in a job of its own that ends with the child killed by its handle. Elsewhere: the process group. */
const end = (child) => { try { if (process.platform === "win32") child.kill(); else process.kill(-child.pid, "SIGKILL"); } catch { /* it has ended */ } };
for (const [signal, code] of [["SIGINT", 130], ["SIGTERM", 143]]) process.on(signal, () => { for (const c of alive) end(c); process.exit(code); });

/** What the caller's shell may hold for Deck or the compilers must not change a result. */
export function cleanEnv(env = process.env) {
  return Object.fromEntries(Object.entries(env).filter(([k]) => !/^(DECK_|HERDR_|VITEST)|^(NODE_OPTIONS|RUSTFLAGS|CARGO_ENCODED_RUSTFLAGS)$/.test(k)));
}

/** What runs inside a check has that check's room and asks for none, for which it might wait for ever (budget.mjs). */
const INSIDE = { DECK_CHECK_ROOM: "none" };

/** → { code, out, ms, state: "ended" | "timeout" | "missing" } */
export function run(cmd, args, { cwd, env = {}, limit, said }) {
  const from = performance.now();
  return new Promise((done) => {
    let out = "", state = "ended";
    const child = spawn(cmd, args, { cwd, env: { ...cleanEnv(), ...INSIDE, ...env }, stdio: ["ignore", "pipe", "pipe"], windowsHide: true, detached: process.platform !== "win32" });
    alive.add(child);
    const timer = setTimeout(() => { state = "timeout"; end(child); }, limit);
    const finish = (code) => { clearTimeout(timer); alive.delete(child); done({ code, out, ms: performance.now() - from, state }); };
    for (const s of [child.stdout, child.stderr]) { s.setEncoding("utf8"); s.on("data", (d) => { out += d; said?.(out); }); }
    child.on("error", (e) => { if (child.pid === undefined) { state = "missing"; out += e.message; finish(null); } });
    child.on("close", finish);
  });
}

/** A server that stays while the caller works: → { url, stop } once it has printed its address. */
export function serve(args, { cwd, env = {}, limit }) {
  return new Promise((done, fail) => {
    let out = "";
    const child = spawn(process.execPath, args, { cwd, env: { ...cleanEnv(), ...INSIDE, ...env }, stdio: ["ignore", "pipe", "pipe"], windowsHide: true, detached: process.platform !== "win32" });
    alive.add(child);
    const stop = () => new Promise((r) => { if (child.exitCode !== null || child.signalCode !== null) return r(); child.once("close", r); end(child); });
    const timer = setTimeout(() => { end(child); fail(new Error(`no server after ${limit / 1000} s\n${out}`)); }, limit);
    child.on("close", () => { clearTimeout(timer); alive.delete(child); fail(new Error(`the server ended\n${out}`)); });
    for (const s of [child.stdout, child.stderr]) { s.setEncoding("utf8"); s.on("data", (d) => { out += d; const url = /^READY (\S+)$/m.exec(out)?.[1]; if (url) { clearTimeout(timer); done({ url, stop }); } }); }
  });
}
