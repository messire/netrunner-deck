/**
 * One run at a time of the same thing on this machine, also from two worktrees: the first does it, the others wait and hear how it ended.
 * The place is a name the system holds for a process (a pipe on Windows, an abstract socket on Linux) and takes back when that process ends, however it ends:
 * there is no lock file that could outlive its owner, and whoever stops waiting only hangs up. On other systems everybody works for himself.
 */
import { createHash } from "node:crypto";
import { connect, createServer } from "node:net";

export const place = (name) => { const id = `deck-check-${createHash("sha256").update(name).digest("hex").slice(0, 32)}`; return process.platform === "win32" ? `\\\\.\\pipe\\${id}` : process.platform === "linux" ? `\0${id}` : null; };
export const pause = (ms) => new Promise((r) => setTimeout(r, ms));

/** → end(outcome) when the place is ours; null when another has it. A system that gives no place stops no check. */
export const take = (path) => new Promise((done) => {
  const waiting = new Set();
  const server = createServer((c) => { waiting.add(c); c.on("error", () => {}); c.on("close", () => waiting.delete(c)); });
  server.on("error", (e) => done(e.code === "EADDRINUSE" ? null : async () => {}));
  server.listen(path, () => done(async (outcome) => {
    // Whoever knocked while this process was busy is let in first.
    await pause(20);
    server.close();
    // A waiting process that hangs must not keep this one from ending.
    for (const c of waiting) { c.end(outcome ? JSON.stringify(outcome) : ""); c.unref(); }
  }));
});

/** What the one who has the place says at its end; null when it ended without a word. */
const hear = (path) => new Promise((done) => {
  let text = "";
  const c = connect(path);
  c.setEncoding("utf8");
  c.on("data", (d) => { text += d; });
  c.on("error", () => {});
  c.on("close", () => { try { done(JSON.parse(text)); } catch { done(null); } });
});

/** → { end } when it is ours to do: call end(outcome), or end() when there is none to pass on. Else, once the other has ended: { said }. */
export async function turn(name, onWait = () => {}) {
  const path = place(name);
  if (!path) return { end: async () => {} };
  const end = await take(path);
  if (end) return { end };
  onWait();
  const said = await hear(path);
  if (!said) await pause(50);
  return { said };
}
