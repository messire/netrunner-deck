// A task is a file that is written once, before Slack is told that it
// arrived, so a task is neither lost nor started twice. What becomes of it
// is a file of its own next to it: several programs work here (the bridge
// of each server of this machine, the agent's reply), and none of them ever
// rewrites what another one wrote.
import { mkdirSync, readFileSync, readdirSync, unlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const KEEP_MS = 30 * 86_400_000;

export const read = (path) => JSON.parse(readFileSync(path, "utf8"));

/** False: it is there already. */
function create(path, value) {
  try { writeFileSync(path, JSON.stringify(value), { flag: "wx" }); return true; }
  catch (e) { if (e.code === "EEXIST") return false; throw e; }
}

export class Tasks {
  constructor(dir) {
    this.dir = join(dir, "tasks");
    mkdirSync(this.dir, { recursive: true });
  }
  path(id) { return join(this.dir, `${id}.json`); }
  add(task) { return create(this.path(task.id), task); }
  /** Who gives it on, and to which MAIN: only the first one does. */
  give(id, to) { return create(join(this.dir, `${id}.given`), to); }
  notGiven(id) { unlinkSync(join(this.dir, `${id}.given`)); }
  /** True for the first to tell the thread this word. */
  tell(id, word) { return create(join(this.dir, `${id}.${word}`), Date.now()); }
  static answered(path) { writeFileSync(path.replace(/\.json$/, ".answered"), ""); }
  /** The tasks nobody has answered yet: `given` is null for one that waits. */
  open(now) {
    const marks = new Map();
    for (const name of readdirSync(this.dir)) {
      // An id has a dot of its own, in Slack's time stamp.
      const at = name.lastIndexOf(".");
      const id = name.slice(0, at);
      if (!marks.has(id)) marks.set(id, new Set());
      marks.get(id).add(name.slice(at + 1));
    }
    const out = [];
    for (const [id, has] of marks) {
      try {
        const task = read(this.path(id));
        if (now - task.at > KEEP_MS) {
          for (const mark of has) unlinkSync(join(this.dir, `${id}.${mark}`));
        } else if (!has.has("answered") && !has.has("silent")) {
          out.push({ ...task, asked: has.has("asks"), given: has.has("given") ? read(join(this.dir, `${id}.given`)) : null });
        }
      } catch { /* being written or cleared away right now: next time */ }
    }
    return out.sort((a, b) => a.at - b.at);
  }
}
