/**
 * What ran when: a journal of events in the git folder, shared by all worktrees, and never sent anywhere.
 * One file per run, written by that run alone, so nothing has to be locked. Each stage is written when it begins and when it ends;
 * a run that was killed or hangs is seen by the end that is missing, and by the sign of life it gave last.
 *
 * Kept: names of checks, reasons, ids, times, results. Never: output, commands, environment, absolute paths, the machine's name.
 *
 * A run is a stage with stages in it: { t, e: "begin", s, in, kind, … } and { t, e: "end", s, … }. Kinds: run, check, and what takes the time:
 * prepare, wait, compile, execute. Whoever waits (for another run, for room on the machine) wraps it: `const w = stage.begin("wait", { why }); …; w.end()`.
 */
import { randomUUID } from "node:crypto";
import { appendFileSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { cpus, totalmem } from "node:os";
import { join } from "node:path";

export const KEEP = { days: 30, files: 2000, bytes: 20e6 };
export const NOTED = ["work", "review", "wait"];
const ALIVE = 20_000;

/** The name of a task, batch or role; null when it is none. */
export const nameOf = (x) => (/^#?[\p{L}\p{N}_.:-]{1,40}$/u.test(x ?? "") ? x.replace(/^#/, "") : null);
/** Free text, short and without anything that looks like an absolute path. */
export const clean = (x) => String(x).replace(/(?<![\w.])(?:[a-z]:[\\/]|\\\\|[/~]\/?)[^\s,;)"']*/gi, "(path)").replace(/\s+/g, " ").slice(0, 160);

export const machine = () => ({ platform: process.platform, arch: process.arch, cores: cpus().length, memoryGb: Math.round(totalmem() / 2 ** 30), node: process.version });

/** Old files go, then the oldest, until number and size fit. */
export function tidy(dir, now = Date.now(), keep = KEEP) {
  let files;
  try { files = readdirSync(dir); } catch { return; }
  const known = files.flatMap((f) => { try { const s = statSync(join(dir, f)); return [{ f, at: s.mtimeMs, size: s.size }]; } catch { return []; } }).sort((a, b) => b.at - a.at);
  let bytes = 0;
  known.forEach(({ f, at, size }, i) => { bytes += size; if (now - at > keep.days * 864e5 || i >= keep.files || bytes > keep.bytes) try { rmSync(join(dir, f)); } catch { /* another run took it */ } });
}

const fileFor = (now) => `${now}-${randomUUID().slice(0, 8)}.jsonl`;

/** Begins the journal of a run: → its stage, { begin(kind, fields) → stage, end(fields) }. A journal that cannot be written stops no check. */
export function begin(dir, fields, { clock = Date.now, alive = ALIVE } = {}) {
  const file = join(dir, fileFor(clock()));
  let next = 0, over = false;
  const write = (event) => { if (!over) try { appendFileSync(file, `${JSON.stringify({ t: clock(), ...event })}\n`); } catch { /* no journal */ } };
  const stage = (kind, more, parent) => {
    const s = next++;
    write({ e: "begin", s, in: parent, kind, ...more });
    return { begin: (k, f) => stage(k, f, s), end: (f) => write({ e: "end", s, ...f }) };
  };
  try { mkdirSync(dir, { recursive: true }); tidy(dir, clock()); } catch { /* no journal */ }
  const run = stage("run", { v: 1, ...fields });
  const beat = setInterval(() => write({ e: "alive" }), alive);
  beat.unref();
  const end = (f) => { run.end(f); over = true; clearInterval(beat); process.off("exit", gone); };
  // A signal ends the process through here too (run.mjs). A kill does not: then the end is missing.
  const gone = (code) => end({ result: code === 130 || code === 143 ? "CANCELLED" : "BROKE OFF" });
  process.on("exit", gone);
  return { ...run, end };
}

/** Every file as { id, events }. A line cut off by a crash is left out. */
export function read(dir) {
  let files;
  try { files = readdirSync(dir).filter((f) => f.endsWith(".jsonl")).sort(); } catch { return []; }
  return files.map((f) => {
    let text = "";
    try { text = readFileSync(join(dir, f), "utf8"); } catch { /* tidied away */ }
    return { id: f.slice(0, -6), events: text.split("\n").flatMap((l) => { try { const e = JSON.parse(l); return e && Number.isFinite(e.t) ? [e] : []; } catch { return []; } }) };
  }).filter((x) => x.events.length);
}

const timeOf = (x) => { const t = typeof x === "number" ? (x < 1e11 ? x * 1000 : x) : typeof x === "string" ? Date.parse(x) : NaN; return Number.isFinite(t) ? Math.round(t) : null; };

/** Intervals of the one who coordinates, a line of JSON each: { kind, task?, batch?, role?, from, to, result? }. All or none are taken. */
export function parseNotes(text) {
  const lines = text.split(/\r?\n/).filter((l) => l.trim());
  if (lines.length > 5000) throw new Error("more than 5000 intervals");
  return lines.map((l, i) => {
    let x;
    try { x = JSON.parse(l); } catch { throw new Error(`line ${i + 1} is not JSON`); }
    const from = timeOf(x?.from), to = timeOf(x?.to);
    if (!NOTED.includes(x?.kind)) throw new Error(`line ${i + 1}: kind is one of ${NOTED.join(", ")}`);
    if (from === null || to === null || to < from) throw new Error(`line ${i + 1}: from and to are times (ISO, or seconds since 1970), to not before from`);
    for (const k of ["task", "batch", "role", "result"]) if (x[k] != null && !nameOf(String(x[k]))) throw new Error(`line ${i + 1}: ${k} is a short name`);
    const name = (k) => (x[k] == null ? undefined : nameOf(String(x[k])));
    return { t: from, e: "noted", kind: x.kind, task: name("task"), batch: name("batch"), role: name("role"), from, to, result: name("result") };
  });
}

/** `note start|end KIND` and `note import FILE`: → what was done; throws what was wrong with it. */
export function note(dir, [what, arg, ...rest], who, { clock = Date.now, input = (f) => readFileSync(f === "-" ? 0 : f, "utf8") } = {}) {
  if (rest.length || !arg || !["start", "end", "import"].includes(what)) throw new Error("note start|end KIND, or note import FILE");
  mkdirSync(dir, { recursive: true });
  const put = (events) => writeFileSync(join(dir, fileFor(clock())), events.map((e) => `${JSON.stringify(e)}\n`).join(""), { flag: "wx" });
  if (what === "import") {
    const all = parseNotes(input(arg)).map((n) => ({ ...n, task: n.task ?? who.task, batch: n.batch ?? who.batch, role: n.role ?? who.role }));
    if (!all.length) throw new Error("no intervals in it");
    put(all);
    tidy(dir, clock());
    return `${all.length} intervals noted`;
  }
  if (!NOTED.includes(arg)) throw new Error(`KIND is one of ${NOTED.join(", ")}`);
  const same = (x, y) => (x ?? null) === (y ?? null);
  const open = read(dir).filter(({ events: [a, ...more] }) => a.e === "start" && !more.some((e) => e.e === "stop") && a.kind === arg && same(a.task, who.task) && same(a.role, who.role) && (!who.batch || same(a.batch, who.batch)));
  if (what === "start") {
    if (open.length) throw new Error(`${arg} of this task and role is open since ${new Date(open[0].events[0].t).toISOString()}: end it, or give another --role`);
    put([{ t: clock(), e: "start", kind: arg, task: who.task, batch: who.batch, role: who.role }]);
    tidy(dir, clock());
    return `${arg} begun`;
  }
  if (!open.length) throw new Error(`no ${arg} of this task and role is open`);
  appendFileSync(join(dir, `${open[0].id}.jsonl`), `\n${JSON.stringify({ t: clock(), e: "stop", result: who.result })}\n`);
  return `${arg} ended`;
}
