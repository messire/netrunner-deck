// One file per task: written before Slack is told that it arrived, so a task
// is neither lost nor started twice.
import { mkdirSync, readFileSync, readdirSync, renameSync, unlinkSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";

const KEEP_MS = 30 * 86_400_000;

export const read = (path) => JSON.parse(readFileSync(path, "utf8"));

export function write(path, task) {
  const tmp = `${path}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(task, null, 1));
  renameSync(tmp, path);
}

export class Tasks {
  constructor(dir) {
    this.dir = join(dir, "tasks");
    mkdirSync(this.dir, { recursive: true });
  }
  path(id) { return join(this.dir, `${id}.json`); }
  /** False: it is here already. */
  add(task) {
    try { writeFileSync(this.path(task.id), JSON.stringify(task, null, 1), { flag: "wx" }); return true; }
    catch (e) { if (e.code === "EEXIST") return false; throw e; }
  }
  /** What the bridge knows of a task goes in; the answer's mark is the other program's. */
  update(id, change) { write(this.path(id), { ...read(this.path(id)), ...change }); }
  /** Several servers of one machine run a bridge each over the same tasks: only one gives a task on. */
  claim(id) {
    try { writeFileSync(join(this.dir, `${id}.claim`), "", { flag: "wx" }); return true; }
    catch (e) { if (e.code === "EEXIST") return false; throw e; }
  }
  unclaim(id) { unlinkSync(join(this.dir, `${id}.claim`)); }
  /** The mark of an answer is a file of its own: two programs never write one file. */
  static answered(path) { writeFileSync(path.replace(/\.json$/, ".answered"), ""); }
  open(now) {
    const names = readdirSync(this.dir);
    const answered = new Set(names.filter((n) => n.endsWith(".answered")).map((n) => basename(n, ".answered")));
    const out = [];
    for (const name of names.filter((n) => n.endsWith(".json"))) {
      const id = basename(name, ".json");
      let task;
      try { task = read(this.path(id)); } catch { continue; }
      if (now - task.at > KEEP_MS) {
        for (const end of [".json", ".answered", ".claim"]) try { unlinkSync(join(this.dir, id + end)); } catch { /* not there */ }
      } else if (!answered.has(id) && task.told !== "silent") out.push(task);
    }
    return out.sort((a, b) => a.at - b.at);
  }
}
