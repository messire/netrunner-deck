// A task is a file that is written once, before Slack is told that it
// arrived, so a task is neither lost nor started twice. What becomes of it
// is a file of its own next to it: several programs work here (the bridge
// of each server of this machine, the agent's reply), and none of them ever
// rewrites what another one wrote.
//
// A phrase of the bridge (`word`) is said by whoever holds `<id>.<word>-sending`,
// and that file then becomes the outcome: `<id>.<word>` (Slack has it),
// `-retry` (not yet, when to try again), `-failed` or `-unknown` (it may have
// arrived). One that stays after a crash holds the phrase back for good:
// nobody knows whether Slack has it.
import { randomUUID } from "node:crypto";
import { closeSync, existsSync, linkSync, mkdirSync, openSync, readFileSync, readdirSync, renameSync, rmSync, statSync, unlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const KEEP_MS = 30 * 86_400_000;

export const read = (path) => JSON.parse(readFileSync(path, "utf8"));

/** Where the file system has no hard links: under its name from the start, and gone again when the write fails. */
function plainly(path, value) {
  const fd = openSync(path, "wx");
  try {
    try { writeFileSync(fd, JSON.stringify(value), { flush: true }); } finally { closeSync(fd); }
  } catch (e) {
    rmSync(path, { force: true });
    throw e;
  }
}

/**
 * False: it is there already. The file gets its name only once it is whole
 * and on the disk: a link, unlike a rename, never replaces one that is there.
 * What a crash leaves (`.tmp`) counts for nothing, `clean` takes it by its age.
 */
function create(path, value) {
  const part = `${path}.${randomUUID()}.tmp`;
  try {
    writeFileSync(part, JSON.stringify(value), { flag: "wx", flush: true });
    try { linkSync(part, path); } catch (e) {
      if (["EEXIST", "ENOSPC", "EIO"].includes(e.code)) throw e;
      plainly(path, value);
    }
    return true;
  } catch (e) {
    if (e.code === "EEXIST") return false;
    throw e;
  } finally {
    try { rmSync(part, { force: true }); } catch { /* cleared away later */ }
  }
}

export class Tasks {
  constructor(dir) {
    this.dir = join(dir, "tasks");
    /** When each task came: that never changes, so `clean` reads a task once. */
    this.times = new Map();
    mkdirSync(this.dir, { recursive: true });
  }
  path(id) { return join(this.dir, `${id}.json`); }
  add(task) { return create(this.path(task.id), task); }
  /** Who gives it on, and to which MAIN: only the first one does. */
  give(id, to) { return create(join(this.dir, `${id}.given`), to); }
  notGiven(id) { unlinkSync(join(this.dir, `${id}.given`)); }
  has(name) { return existsSync(join(this.dir, name)); }
  /** Which attempt to say the word is due now, from 1; 0 for none. */
  attempt(id, word, now) {
    if (["answered", word, `${word}-failed`, `${word}-unknown`].some((mark) => this.has(`${id}.${mark}`))) return 0;
    if (!this.has(`${id}.${word}-retry`)) return 1;
    const { attempt, next } = read(join(this.dir, `${id}.${word}-retry`));
    return now >= next ? attempt + 1 : 0;
  }
  /** True for the one who may say it (`name`: `<id>.<word>`), until it settles that. */
  reserve(name, value) { return create(join(this.dir, `${name}-sending`), value); }
  /** The outcome in one step; null: nothing was tried. */
  settle(name, outcome) {
    const held = join(this.dir, `${name}-sending`);
    if (!outcome) { rmSync(held, { force: true }); return; }
    const { mark, ...value } = outcome;
    writeFileSync(held, JSON.stringify(value));
    renameSync(held, join(this.dir, name + mark));
  }
  /** The phrases somebody began to say and did not settle. */
  unfinished() {
    const out = [];
    for (const [id, has] of this.marks()) {
      if (has.has("answered")) continue;
      for (const mark of has) if (mark.endsWith("-sending")) out.push(`${id}.${mark.slice(0, -"-sending".length)}`);
    }
    return out;
  }
  static answered(path) { writeFileSync(path.replace(/\.json$/, ".answered"), ""); }
  /** What there is of each task, by the names of its files. */
  marks() {
    const marks = new Map();
    for (const name of readdirSync(this.dir)) {
      // An id has a dot of its own, in Slack's time stamp.
      const at = name.lastIndexOf(".");
      const id = name.slice(0, at);
      if (!marks.has(id)) marks.set(id, new Set());
      marks.get(id).add(name.slice(at + 1));
    }
    return marks;
  }
  /**
   * The tasks nobody has answered yet: `given` is null for one that waits.
   * This runs every few seconds, so of those that are done only the names
   * are looked at.
   */
  open(now) {
    const out = [];
    for (const [id, has] of this.marks()) {
      if (!has.has("json") || has.has("answered") || has.has("silent")) continue;
      try {
        const task = read(this.path(id));
        if (now - task.at > KEEP_MS) continue;
        out.push({ ...task, asked: has.has("asks"), given: has.has("given") ? read(join(this.dir, `${id}.given`)) : null });
      } catch { /* being written or cleared away right now: next time */ }
    }
    return out.sort((a, b) => a.at - b.at);
  }
  /** Clears away what is too old. Another bridge may be at it too. */
  clean(now) {
    const marks = this.marks();
    for (const id of this.times.keys()) if (!marks.get(id)?.has("json")) this.times.delete(id);
    for (const [id, has] of marks) {
      try {
        if (now - this.since(id, has) <= KEEP_MS) continue;
        // The task first: marks without one are cleared away later, a task without its marks would start again.
        for (const mark of new Set(["json", ...has])) rmSync(join(this.dir, `${id}.${mark}`), { force: true });
      } catch { /* next time */ }
    }
  }
  /** When the task came. Without one that can be read, the age of the files counts. */
  since(id, has) {
    if (!this.times.has(id)) {
      let at;
      try { ({ at } = read(this.path(id))); } catch { /* gone, or cut off */ }
      if (!Number.isFinite(at)) return Math.max(...[...has].map((mark) => statSync(join(this.dir, `${id}.${mark}`)).mtimeMs));
      this.times.set(id, at);
    }
    return this.times.get(id);
  }
}
